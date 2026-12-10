//! Oxigraph アダプタ（既定のバックエンド）。
//!
//! 写し方: 事実・提案・変更・接続・衝突・記録を、それぞれ名前つきのノード 1 つに、文字列のプロパティ
//! として持つ（M-A: 事実ごとに行のノードを作り、出典と版をその行に付ける）。RDF-star の三つ組を
//! 目的語・注釈に使う写し方は採らなかった（理由は決定の記録 0015）。この写し方は trait の外に出さない。
//!
//! 排他: 書き込みは `Mutex` で直列にし、1 回の書き込みは Oxigraph の 1 トランザクションに入れる。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use oxigraph::model::vocab::rdf;
use oxigraph::model::{
    GraphNameRef, Literal as OxLiteral, NamedNode, NamedNodeRef, NamedOrBlankNodeRef, Quad, Term,
    TermRef,
};
use oxigraph::store::Store as OxStore;

use crate::backend::{AppliedChange, Backend, ChangeSet};
use crate::error::{BackendError, Error};
use crate::model::{
    Change, ChangeKind, ConflictKind, ConflictStatus, ConflictTarget, FactQuery, LinkFilter,
    NewRecord, ProposalDecision, ProposalState, RawBasis, RawConflict, RawLink, RawNewConflict,
    RawProposal, RawStoredFact, Record, ResolutionRecord, Timestamp,
};
use crate::types::{
    ActorId, ChangeId, ConflictId, IndividualId, Iri, LinkId, Literal, ProposalId, RawSource,
    RecordId, Term as FactTerm, TypeId, VersionNo,
};
use crate::wire;

const NS: &str = "urn:ontologic:";

type BResult<T> = Result<T, BackendError>;

fn st<E: std::fmt::Display>(e: E) -> BackendError {
    BackendError::Storage(e.to_string())
}

fn pred(name: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}p:{name}"))
}

fn node(kind: &str, id: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}e:{kind}:{id}"))
}

fn class(name: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}c:{name}"))
}

fn hex(s: &str) -> String {
    use std::fmt::Write as _;
    s.bytes().fold(String::new(), |mut o, b| {
        let _ = write!(o, "{b:02x}");
        o
    })
}

fn unhex(s: &str) -> BResult<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return Err(BackendError::Storage("壊れた 16 進".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(st))
        .collect()
}

fn num(s: &str) -> BResult<u64> {
    s.parse().map_err(st)
}

/// 1 回の書き込み。コミットまで保存先に触れない。
#[derive(Default)]
struct Batch {
    adds: Vec<Quad>,
    dels: Vec<Quad>,
}

type Props = HashMap<String, String>;

pub struct OxigraphBackend {
    store: OxStore,
    write: Mutex<()>,
}

impl OxigraphBackend {
    /// # Errors
    /// ストアの生成に失敗したとき。
    pub fn in_memory() -> Result<Self, Error> {
        Ok(OxigraphBackend {
            store: OxStore::new().map_err(|e| Error::Backend(e.to_string()))?,
            write: Mutex::new(()),
        })
    }

    /// 永続のストア（RocksDB）を開く。
    ///
    /// # Errors
    /// 開けないとき。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Ok(OxigraphBackend {
            store: OxStore::open(path).map_err(|e| Error::Backend(e.to_string()))?,
            write: Mutex::new(()),
        })
    }

    fn lock(&self) -> BResult<std::sync::MutexGuard<'_, ()>> {
        self.write
            .lock()
            .map_err(|_| BackendError::Storage("書き込みの排他が壊れた".into()))
    }

    // ---- 読み取りの部品 ----

    fn props(&self, n: &NamedNode) -> BResult<Props> {
        let mut out = HashMap::new();
        let subject: NamedOrBlankNodeRef<'_> = n.into();
        for q in self.store.quads_for_pattern(
            Some(subject),
            None,
            None,
            Some(GraphNameRef::DefaultGraph),
        ) {
            let q = q.map_err(st)?;
            if let (Some(name), Term::Literal(l)) =
                (q.predicate.as_str().strip_prefix(&format!("{NS}p:")), q.object)
            {
                out.insert(name.to_string(), l.value().to_string());
            }
        }
        Ok(out)
    }

    fn get(&self, n: &NamedNode, name: &str) -> BResult<Option<String>> {
        let p = pred(name);
        let subject: NamedOrBlankNodeRef<'_> = n.into();
        match self
            .store
            .quads_for_pattern(
                Some(subject),
                Some(p.as_ref()),
                None,
                Some(GraphNameRef::DefaultGraph),
            )
            .next()
        {
            Some(q) => match q.map_err(st)?.object {
                Term::Literal(l) => Ok(Some(l.value().to_string())),
                _ => Err(BackendError::Storage("文字列でない値".into())),
            },
            None => Ok(None),
        }
    }

    fn exists(&self, n: &NamedNode) -> BResult<bool> {
        let subject: NamedOrBlankNodeRef<'_> = n.into();
        match self
            .store
            .quads_for_pattern(
                Some(subject),
                Some(rdf::TYPE),
                None,
                Some(GraphNameRef::DefaultGraph),
            )
            .next()
        {
            Some(q) => {
                q.map_err(st)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// プロパティが `value` のノードを集める。
    fn nodes_with(&self, name: &str, value: &str) -> BResult<Vec<NamedNode>> {
        let p = pred(name);
        let lit = OxLiteral::new_simple_literal(value);
        let obj: TermRef<'_> = (&lit).into();
        let mut out = Vec::new();
        for q in self.store.quads_for_pattern(
            None,
            Some(p.as_ref()),
            Some(obj),
            Some(GraphNameRef::DefaultGraph),
        ) {
            if let oxigraph::model::NamedOrBlankNode::NamedNode(n) = q.map_err(st)?.subject {
                out.push(n);
            }
        }
        Ok(out)
    }

    /// 型 `cls` のノードを番号順に集める。
    fn nodes_of(&self, cls: &str) -> BResult<Vec<NamedNode>> {
        let c = class(cls);
        let obj: TermRef<'_> = (&c).into();
        let mut out = Vec::new();
        for q in self.store.quads_for_pattern(
            None,
            Some(rdf::TYPE),
            Some(obj),
            Some(GraphNameRef::DefaultGraph),
        ) {
            if let oxigraph::model::NamedOrBlankNode::NamedNode(n) = q.map_err(st)?.subject {
                out.push(n);
            }
        }
        out.sort_by_key(|n| tail_num(n.as_str()));
        Ok(out)
    }

    fn meta(&self) -> NamedNode {
        node("meta", "0")
    }

    fn counter(&self, name: &str) -> BResult<u64> {
        match self.get(&self.meta(), name)? {
            Some(v) => num(&v),
            None => Ok(0),
        }
    }

    // ---- 書き込みの部品 ----

    fn set(&self, b: &mut Batch, n: &NamedNode, name: &str, value: impl Into<String>) -> BResult<()> {
        self.unset(b, n, name)?;
        b.adds.push(Quad::new(
            n.clone(),
            pred(name),
            OxLiteral::new_simple_literal(value.into()),
            oxigraph::model::GraphName::DefaultGraph,
        ));
        Ok(())
    }

    fn unset(&self, b: &mut Batch, n: &NamedNode, name: &str) -> BResult<()> {
        // 同じ書き込みの中で先に足した値は、足した列から外す
        let p = pred(name);
        b.adds.retain(|q| !(q.subject == n.clone().into() && q.predicate == p));
        let subject: NamedOrBlankNodeRef<'_> = n.into();
        for q in self.store.quads_for_pattern(
            Some(subject),
            Some(p.as_ref()),
            None,
            Some(GraphNameRef::DefaultGraph),
        ) {
            b.dels.push(q.map_err(st)?);
        }
        Ok(())
    }

    fn declare(&self, b: &mut Batch, n: &NamedNode, cls: &str) {
        b.adds.push(Quad::new(
            n.clone(),
            rdf::TYPE,
            class(cls),
            oxigraph::model::GraphName::DefaultGraph,
        ));
    }

    fn commit(&self, b: Batch) -> BResult<()> {
        self.store
            .transaction(|mut tx| {
                for q in &b.dels {
                    tx.remove(q)?;
                }
                for q in &b.adds {
                    tx.insert(q)?;
                }
                Ok::<(), oxigraph::store::StorageError>(())
            })
            .map_err(st)
    }

    // ---- 行の読み書き ----

    fn row(&self, n: &NamedNode) -> BResult<RawStoredFact> {
        let p = self.props(n)?;
        let get = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("事実の行に {k} が無い")))
        };
        let object = match get("ot")?.as_str() {
            "i" => FactTerm::Iri(Iri(get("ov")?.clone())),
            "l" => FactTerm::Literal(Literal {
                lexical: get("ov")?.clone(),
                language: p.get("olang").cloned(),
                datatype: p.get("odt").cloned().map(Iri),
            }),
            "n" => FactTerm::NoRecord,
            other => return Err(BackendError::Storage(format!("未知の目的語の種別 {other}"))),
        };
        Ok(RawStoredFact {
            subject: Iri(get("s")?.clone()),
            predicate: Iri(get("p")?.clone()),
            object,
            source: RawSource {
                record: RecordId(get("rec")?.clone()),
                location: get("loc")?.clone(),
            },
            introduced: VersionNo(num(get("introduced")?)?),
            retracted: p.get("retracted").map(|v| num(v)).transpose()?.map(VersionNo),
            change: ChangeId(num(get("change")?)?),
        })
    }

    fn visible(r: &RawStoredFact, at: Option<VersionNo>) -> bool {
        match at {
            None => r.retracted.is_none(),
            Some(n) => r.introduced <= n && r.retracted.is_none_or(|x| n < x),
        }
    }

    fn rows_where(&self, nodes: Vec<NamedNode>, at: Option<VersionNo>) -> BResult<Vec<RawStoredFact>> {
        let mut nodes = nodes;
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        let mut out = Vec::new();
        for n in nodes {
            let r = self.row(&n)?;
            if Self::visible(&r, at) {
                out.push(r);
            }
        }
        Ok(out)
    }

    fn proposal_from(&self, n: &NamedNode) -> BResult<RawProposal> {
        let p = self.props(n)?;
        let state = match p.get("state").map(String::as_str) {
            Some("open") => ProposalState::Open,
            Some("confirmed") => ProposalState::Confirmed,
            Some("withdrawn") => ProposalState::Withdrawn,
            Some("rejected") => ProposalState::Rejected,
            _ => return Err(BackendError::Storage("提案の状態が壊れている".into())),
        };
        let field = |k: &str| -> BResult<String> {
            p.get(k)
                .cloned()
                .ok_or_else(|| BackendError::Storage(format!("提案に {k} が無い")))
        };
        let decision = match p.get("dec_by") {
            Some(by) => Some(ProposalDecision {
                by: ActorId(by.clone()),
                reason: p.get("dec_reason").cloned(),
                at: Timestamp(p.get("dec_at").map_or(Ok(0), |v| v.parse()).map_err(st)?),
            }),
            None => None,
        };
        Ok(RawProposal {
            id: ProposalId(tail_num(n.as_str())),
            proposed_by: ActorId(field("by")?),
            payload: field("payload")?,
            state,
            decision,
        })
    }

    fn conflict_from(&self, n: &NamedNode) -> BResult<RawConflict> {
        let p = self.props(n)?;
        let field = |k: &str| -> BResult<String> {
            p.get(k)
                .cloned()
                .ok_or_else(|| BackendError::Storage(format!("衝突に {k} が無い")))
        };
        let status = match field("status")?.as_str() {
            "open" => ConflictStatus::Open,
            "resolved" => ConflictStatus::Resolved,
            _ => return Err(BackendError::Storage("衝突の状態が壊れている".into())),
        };
        let resolution = match p.get("res_by") {
            Some(by) => Some(ResolutionRecord {
                by: by.clone(),
                proposed_by: p.get("res_proposed_by").cloned(),
                basis: field("res_basis")?,
                at: Timestamp(field("res_at")?.parse().map_err(st)?),
            }),
            None => None,
        };
        Ok(RawConflict {
            id: ConflictId(tail_num(n.as_str())),
            target: parse_target(&field("target")?)?,
            kind: parse_kind(&field("kind")?),
            payload: field("payload")?,
            status,
            resolution,
            pending_proposal: p
                .get("pending")
                .map(|v| num(v).map(ProposalId))
                .transpose()?,
        })
    }

    fn link_from(&self, n: &NamedNode) -> BResult<RawLink> {
        let p = self.props(n)?;
        let field = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("接続に {k} が無い")))
        };
        let ind = |k: &str| -> BResult<IndividualId> {
            IndividualId::from_key(field(k)?)
                .ok_or_else(|| BackendError::Storage("個体の保存形が壊れている".into()))
        };
        let basis = |s: &str| -> BResult<RawBasis> {
            wire::raw_basis_from_json(s).map_err(|e| BackendError::Storage(e.to_string()))
        };
        Ok(RawLink {
            id: LinkId(tail_num(n.as_str())),
            a: ind("a")?,
            b: ind("b")?,
            basis: basis(field("basis")?)?,
            proposed_by: ActorId(field("proposed_by")?.clone()),
            decided_by: ActorId(field("decided_by")?.clone()),
            introduced: VersionNo(num(field("introduced")?)?),
            revoked: p.get("revoked").map(|v| num(v)).transpose()?.map(VersionNo),
            revoke_basis: p.get("revoke_basis").map(|s| basis(s)).transpose()?,
            revoke_proposed_by: p.get("revoke_proposed_by").cloned().map(ActorId),
            revoked_by: p.get("revoked_by").cloned().map(ActorId),
        })
    }
}

fn tail_num(iri: &str) -> u64 {
    iri.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn target_str(t: &ConflictTarget) -> String {
    match t {
        ConflictTarget::Individual(i) => format!("ind:{}", i.key()),
        ConflictTarget::Fact(k) => format!("fact:{k}"),
        ConflictTarget::Link(l) => format!("link:{}", l.0),
        ConflictTarget::Type(t) => format!("type:{}", t.0),
    }
}

fn parse_target(s: &str) -> BResult<ConflictTarget> {
    let bad = || BackendError::Storage("衝突の対象が壊れている".into());
    let (k, v) = s.split_once(':').ok_or_else(bad)?;
    Ok(match k {
        "ind" => ConflictTarget::Individual(IndividualId::from_key(v).ok_or_else(bad)?),
        "fact" => ConflictTarget::Fact(v.to_string()),
        "link" => ConflictTarget::Link(LinkId(num(v)?)),
        "type" => ConflictTarget::Type(TypeId(v.to_string())),
        _ => return Err(bad()),
    })
}

fn kind_str(k: &ConflictKind) -> String {
    match k {
        ConflictKind::Identity => "identity".into(),
        ConflictKind::TypeMismatch => "type_mismatch".into(),
        ConflictKind::SourceContradiction => "source_contradiction".into(),
        ConflictKind::Other(s) => format!("other:{s}"),
    }
}

fn parse_kind(s: &str) -> ConflictKind {
    match s {
        "identity" => ConflictKind::Identity,
        "type_mismatch" => ConflictKind::TypeMismatch,
        "source_contradiction" => ConflictKind::SourceContradiction,
        other => ConflictKind::Other(other.strip_prefix("other:").unwrap_or(other).to_string()),
    }
}

fn state_str(s: ProposalState) -> &'static str {
    match s {
        ProposalState::Open => "open",
        ProposalState::Confirmed => "confirmed",
        ProposalState::Withdrawn => "withdrawn",
        ProposalState::Rejected => "rejected",
    }
}

fn kinds_str(k: &[ChangeKind]) -> String {
    k.iter()
        .map(|k| match k {
            ChangeKind::Facts => "facts",
            ChangeKind::TypeChange => "type",
            ChangeKind::IdentityClaim => "claim",
            ChangeKind::IdentityRevoke => "revoke",
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_kinds(s: &str) -> Vec<ChangeKind> {
    s.split(',')
        .filter_map(|k| match k {
            "facts" => Some(ChangeKind::Facts),
            "type" => Some(ChangeKind::TypeChange),
            "claim" => Some(ChangeKind::IdentityClaim),
            "revoke" => Some(ChangeKind::IdentityRevoke),
            _ => None,
        })
        .collect()
}

fn key_node(canonical: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}k:{}", hex(canonical)))
}

impl Backend for OxigraphBackend {
    fn apply(&self, cs: ChangeSet, expected: VersionNo) -> BResult<AppliedChange> {
        let _g = self.lock()?;
        let version = self.counter("version")?;
        if expected.0 != version {
            return Err(BackendError::Stale);
        }
        let new_version = version + 1;
        let mut b = Batch::default();

        // 提案の遷移 Open → Confirmed（契約 8）
        let pn = node("proposal", &cs.proposal.0.to_string());
        if !self.exists(&pn)? {
            return Err(BackendError::NotFound(format!("提案 {}", cs.proposal.0)));
        }
        if self.get(&pn, "state")?.as_deref() != Some("open") {
            return Err(BackendError::ProposalNotOpen(cs.proposal));
        }

        // 前提: 開いた衝突が無いこと（契約 9）
        if !cs.guards.is_empty() {
            let open: Vec<(String, String)> = self
                .nodes_with("status", "open")?
                .iter()
                .map(|n| {
                    Ok((
                        self.get(n, "target")?.unwrap_or_default(),
                        self.get(n, "kind")?.unwrap_or_default(),
                    ))
                })
                .collect::<BResult<_>>()?;
            for g in &cs.guards {
                let t = target_str(&g.target);
                let k = g.kind.as_ref().map(kind_str);
                if open.iter().any(|(ot, ok)| *ot == t && k.as_ref().is_none_or(|k| k == ok)) {
                    return Err(BackendError::OpenConflict);
                }
            }
        }

        let change_no = self.counter("seq_change")? + 1;
        let mut row_seq = self.counter("seq_row")?;
        let mut link_seq = self.counter("seq_link")?;
        // 同じ書き込みの中での有効な行（key ノード → 行のノード）
        let mut overlay: HashMap<String, Option<String>> = HashMap::new();
        let active = |this: &Self, overlay: &HashMap<String, Option<String>>, kn: &NamedNode| -> BResult<Option<String>> {
            match overlay.get(kn.as_str()) {
                Some(v) => Ok(v.clone()),
                None => this.get(kn, "active"),
            }
        };

        // 取り下げ（先に処理し、同じ提案の中で取り下げて足し直せるようにする）
        for r in &cs.retract_facts {
            let kn = key_node(&r.key.canonical());
            let Some(row_iri) = active(self, &overlay, &kn)? else {
                return Err(BackendError::NotFound("取り下げる有効な事実".into()));
            };
            let row = NamedNode::new_unchecked(row_iri);
            self.set(&mut b, &row, "retracted", new_version.to_string())?;
            self.set(
                &mut b,
                &row,
                "retract_basis",
                format!("{}#{}", r.basis.record().0, r.basis.location().0),
            )?;
            self.unset(&mut b, &kn, "active")?;
            overlay.insert(kn.as_str().to_string(), None);
        }
        for f in &cs.add_facts {
            let kn = key_node(&f.key().canonical());
            if active(self, &overlay, &kn)?.is_some() {
                return Err(BackendError::AlreadyConfirmed);
            }
            row_seq += 1;
            let row = node("row", &row_seq.to_string());
            self.declare(&mut b, &row, "Row");
            self.set(&mut b, &row, "s", f.subject().0.clone())?;
            self.set(&mut b, &row, "p", f.predicate().0.clone())?;
            match f.object() {
                FactTerm::Iri(i) => {
                    self.set(&mut b, &row, "ot", "i")?;
                    self.set(&mut b, &row, "ov", i.0.clone())?;
                }
                FactTerm::Literal(l) => {
                    self.set(&mut b, &row, "ot", "l")?;
                    self.set(&mut b, &row, "ov", l.lexical.clone())?;
                    if let Some(lang) = &l.language {
                        self.set(&mut b, &row, "olang", lang.clone())?;
                    }
                    if let Some(dt) = &l.datatype {
                        self.set(&mut b, &row, "odt", dt.0.clone())?;
                    }
                }
                FactTerm::NoRecord => self.set(&mut b, &row, "ot", "n")?,
            }
            self.set(&mut b, &row, "rec", f.source().record().0.clone())?;
            self.set(&mut b, &row, "loc", f.source().location().0.clone())?;
            self.set(&mut b, &row, "introduced", new_version.to_string())?;
            self.set(&mut b, &row, "change", change_no.to_string())?;
            self.set(&mut b, &kn, "active", row.as_str().to_string())?;
            overlay.insert(kn.as_str().to_string(), Some(row.as_str().to_string()));
        }

        // 接続の確定（採番は apply が行う）
        let mut new_links = Vec::new();
        for c in &cs.claims {
            link_seq += 1;
            let ln = node("link", &link_seq.to_string());
            self.declare(&mut b, &ln, "Link");
            self.set(&mut b, &ln, "a", c.a.key())?;
            self.set(&mut b, &ln, "b", c.b.key())?;
            self.set(&mut b, &ln, "basis", wire::basis_to_json(&c.basis).map_err(st)?)?;
            self.set(&mut b, &ln, "proposed_by", cs.proposed_by.0.clone())?;
            self.set(&mut b, &ln, "decided_by", cs.decided_by.0.clone())?;
            self.set(&mut b, &ln, "introduced", new_version.to_string())?;
            new_links.push(LinkId(link_seq));
        }
        let mut revoked_now: Vec<LinkId> = Vec::new();
        for r in &cs.revokes {
            let ln = node("link", &r.link.0.to_string());
            if !self.exists(&ln)? {
                return Err(BackendError::NotFound(format!("接続 {}", r.link.0)));
            }
            if self.get(&ln, "revoked")?.is_some() || revoked_now.contains(&r.link) {
                return Err(BackendError::AlreadyRevoked);
            }
            revoked_now.push(r.link);
            self.set(&mut b, &ln, "revoked", new_version.to_string())?;
            self.set(&mut b, &ln, "revoke_basis", wire::basis_to_json(&r.basis).map_err(st)?)?;
            // #44: 取り消しにも提案者を残す
            self.set(&mut b, &ln, "revoke_proposed_by", cs.proposed_by.0.clone())?;
            self.set(&mut b, &ln, "revoked_by", cs.decided_by.0.clone())?;
        }

        // 提案に結び付いた衝突を同じ単位で閉じる（契約 8）
        for (cid, res) in &cs.resolve_conflicts {
            let cn = node("conflict", &cid.0.to_string());
            if self.get(&cn, "status")?.as_deref() != Some("open")
                || self.get(&cn, "pending")?.as_deref() != Some(&cs.proposal.0.to_string())
            {
                return Err(BackendError::ConflictState(*cid));
            }
            self.write_resolution(&mut b, &cn, res)?;
        }

        self.set(&mut b, &pn, "state", "confirmed")?;
        self.set(&mut b, &pn, "dec_by", cs.decided_by.0.clone())?;
        self.set(&mut b, &pn, "dec_at", cs.at.0.to_string())?;

        let cn = node("change", &change_no.to_string());
        self.declare(&mut b, &cn, "Change");
        self.set(&mut b, &cn, "version", new_version.to_string())?;
        self.set(&mut b, &cn, "proposal", cs.proposal.0.to_string())?;
        self.set(&mut b, &cn, "proposed_by", cs.proposed_by.0.clone())?;
        self.set(&mut b, &cn, "decided_by", cs.decided_by.0.clone())?;
        self.set(&mut b, &cn, "at", cs.at.0.to_string())?;
        self.set(&mut b, &cn, "kinds", kinds_str(&cs.kinds))?;

        let meta = self.meta();
        self.declare(&mut b, &meta, "Meta");
        self.set(&mut b, &meta, "version", new_version.to_string())?;
        self.set(&mut b, &meta, "seq_change", change_no.to_string())?;
        self.set(&mut b, &meta, "seq_row", row_seq.to_string())?;
        self.set(&mut b, &meta, "seq_link", link_seq.to_string())?;
        self.commit(b)?;

        Ok(AppliedChange {
            change: Change {
                id: ChangeId(change_no),
                version: VersionNo(new_version),
                proposal: cs.proposal,
                proposed_by: cs.proposed_by,
                decided_by: cs.decided_by,
                at: cs.at,
                kinds: cs.kinds,
            },
            links: new_links,
        })
    }

    fn put_record(&self, rec: NewRecord) -> BResult<RecordId> {
        let _g = self.lock()?;
        let n = node("record", &hex(&rec.id.0));
        if self.exists(&n)? {
            return Ok(rec.id);
        }
        let mut b = Batch::default();
        self.declare(&mut b, &n, "Record");
        self.set(&mut b, &n, "id", rec.id.0.clone())?;
        self.set(&mut b, &n, "content", hex_bytes(&rec.content))?;
        self.set(&mut b, &n, "origin", rec.origin)?;
        self.set(&mut b, &n, "at", rec.registered_at.0.to_string())?;
        self.commit(b)?;
        Ok(rec.id)
    }

    fn record(&self, id: &RecordId) -> BResult<Option<Record>> {
        let n = node("record", &hex(&id.0));
        if !self.exists(&n)? {
            return Ok(None);
        }
        let p = self.props(&n)?;
        let field = |k: &str| -> BResult<&String> {
            p.get(k).ok_or_else(|| BackendError::Storage(format!("記録に {k} が無い")))
        };
        Ok(Some(Record {
            id: id.clone(),
            content: unhex(field("content")?)?,
            origin: field("origin")?.clone(),
            registered_at: Timestamp(field("at")?.parse().map_err(st)?),
        }))
    }

    fn put_proposal(&self, by: ActorId, payload: String) -> BResult<ProposalId> {
        let _g = self.lock()?;
        let id = self.counter("seq_proposal")? + 1;
        let n = node("proposal", &id.to_string());
        let mut b = Batch::default();
        self.declare(&mut b, &n, "Proposal");
        self.set(&mut b, &n, "by", by.0)?;
        self.set(&mut b, &n, "payload", payload)?;
        self.set(&mut b, &n, "state", "open")?;
        let meta = self.meta();
        self.declare(&mut b, &meta, "Meta");
        self.set(&mut b, &meta, "seq_proposal", id.to_string())?;
        self.commit(b)?;
        Ok(ProposalId(id))
    }

    fn proposal(&self, id: ProposalId) -> BResult<Option<RawProposal>> {
        let n = node("proposal", &id.0.to_string());
        if !self.exists(&n)? {
            return Ok(None);
        }
        Ok(Some(self.proposal_from(&n)?))
    }

    fn proposals(&self, state: ProposalState) -> BResult<Vec<RawProposal>> {
        let mut nodes = self.nodes_with("state", state_str(state))?;
        nodes.retain(|n| n.as_str().contains(":e:proposal:"));
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        nodes.iter().map(|n| self.proposal_from(n)).collect()
    }

    fn close_proposal(
        &self,
        id: ProposalId,
        to: ProposalState,
        d: ProposalDecision,
    ) -> BResult<()> {
        if !matches!(to, ProposalState::Withdrawn | ProposalState::Rejected) {
            return Err(BackendError::Storage(
                "Confirmed への遷移は apply の中だけ".into(),
            ));
        }
        let _g = self.lock()?;
        let n = node("proposal", &id.0.to_string());
        if !self.exists(&n)? {
            return Err(BackendError::NotFound(format!("提案 {}", id.0)));
        }
        if self.get(&n, "state")?.as_deref() != Some("open") {
            return Err(BackendError::ProposalNotOpen(id));
        }
        let mut b = Batch::default();
        self.set(&mut b, &n, "state", state_str(to))?;
        self.set(&mut b, &n, "dec_by", d.by.0)?;
        if let Some(r) = d.reason {
            self.set(&mut b, &n, "dec_reason", r)?;
        }
        self.set(&mut b, &n, "dec_at", d.at.0.to_string())?;
        // 衝突の結び付けを同じ単位で外す（衝突は Open のまま）
        for c in self.nodes_with("pending", &id.0.to_string())? {
            self.unset(&mut b, &c, "pending")?;
        }
        self.commit(b)
    }

    fn version(&self) -> BResult<VersionNo> {
        Ok(VersionNo(self.counter("version")?))
    }

    fn facts(&self, q: &FactQuery, at: Option<VersionNo>) -> BResult<Vec<RawStoredFact>> {
        let nodes = if let Some(s) = &q.subject {
            self.nodes_with("s", &s.0)?
        } else if let Some(p) = &q.predicate {
            self.nodes_with("p", &p.0)?
        } else {
            self.nodes_of("Row")?
        };
        let mut rows = self.rows_where(nodes, at)?;
        rows.retain(|r| {
            q.subject.as_ref().is_none_or(|s| *s == r.subject)
                && q.predicate.as_ref().is_none_or(|p| *p == r.predicate)
                && q.object.as_ref().is_none_or(|o| *o == r.object)
        });
        Ok(rows)
    }

    fn facts_by_source(
        &self,
        rec: &RecordId,
        loc: Option<&str>,
        at: Option<VersionNo>,
    ) -> BResult<Vec<RawStoredFact>> {
        let mut rows = self.rows_where(self.nodes_with("rec", &rec.0)?, at)?;
        rows.retain(|r| loc.is_none_or(|l| l == r.source.location));
        Ok(rows)
    }

    fn links(&self, f: LinkFilter, at: Option<VersionNo>) -> BResult<Vec<RawLink>> {
        let mut out = Vec::new();
        for n in self.nodes_of("Link")? {
            let l = self.link_from(&n)?;
            let ok = match f {
                LinkFilter::All => true,
                LinkFilter::Active => match at {
                    None => l.revoked.is_none(),
                    Some(v) => l.introduced <= v && l.revoked.is_none_or(|r| v < r),
                },
            };
            if ok {
                out.push(l);
            }
        }
        Ok(out)
    }

    fn changes(&self, since: Option<VersionNo>) -> BResult<Vec<Change>> {
        let mut out = Vec::new();
        for n in self.nodes_of("Change")? {
            let p = self.props(&n)?;
            let field = |k: &str| -> BResult<&String> {
                p.get(k).ok_or_else(|| BackendError::Storage(format!("変更に {k} が無い")))
            };
            let version = VersionNo(num(field("version")?)?);
            if since.is_some_and(|s| version <= s) {
                continue;
            }
            out.push(Change {
                id: ChangeId(tail_num(n.as_str())),
                version,
                proposal: ProposalId(num(field("proposal")?)?),
                proposed_by: ActorId(field("proposed_by")?.clone()),
                decided_by: ActorId(field("decided_by")?.clone()),
                at: Timestamp(field("at")?.parse().map_err(st)?),
                kinds: parse_kinds(field("kinds")?),
            });
        }
        Ok(out)
    }

    fn put_conflict(&self, c: RawNewConflict) -> BResult<ConflictId> {
        let _g = self.lock()?;
        let id = self.counter("seq_conflict")? + 1;
        let n = node("conflict", &id.to_string());
        let mut b = Batch::default();
        self.declare(&mut b, &n, "Conflict");
        self.set(&mut b, &n, "target", target_str(&c.target))?;
        self.set(&mut b, &n, "kind", kind_str(&c.kind))?;
        self.set(&mut b, &n, "payload", c.payload)?;
        self.set(&mut b, &n, "status", "open")?;
        let meta = self.meta();
        self.declare(&mut b, &meta, "Meta");
        self.set(&mut b, &meta, "seq_conflict", id.to_string())?;
        self.commit(b)?;
        Ok(ConflictId(id))
    }

    fn conflicts(&self, st_: ConflictStatus) -> BResult<Vec<RawConflict>> {
        let s = match st_ {
            ConflictStatus::Open => "open",
            ConflictStatus::Resolved => "resolved",
        };
        let mut nodes = self.nodes_with("status", s)?;
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        nodes.iter().map(|n| self.conflict_from(n)).collect()
    }

    fn attach_proposal(&self, id: ConflictId, p: ProposalId) -> BResult<()> {
        let _g = self.lock()?;
        let cn = node("conflict", &id.0.to_string());
        if !self.exists(&cn)? {
            return Err(BackendError::NotFound(format!("衝突 {}", id.0)));
        }
        if self.get(&cn, "status")?.as_deref() != Some("open") || self.get(&cn, "pending")?.is_some() {
            return Err(BackendError::ConflictState(id));
        }
        let pn = node("proposal", &p.0.to_string());
        if !self.exists(&pn)? {
            return Err(BackendError::NotFound(format!("提案 {}", p.0)));
        }
        if self.get(&pn, "state")?.as_deref() != Some("open") {
            return Err(BackendError::ProposalNotOpen(p));
        }
        let mut b = Batch::default();
        self.set(&mut b, &cn, "pending", p.0.to_string())?;
        self.commit(b)
    }

    fn resolve_conflict(&self, id: ConflictId, r: ResolutionRecord) -> BResult<()> {
        let _g = self.lock()?;
        let cn = node("conflict", &id.0.to_string());
        if !self.exists(&cn)? {
            return Err(BackendError::NotFound(format!("衝突 {}", id.0)));
        }
        if self.get(&cn, "status")?.as_deref() != Some("open") {
            return Err(BackendError::ConflictState(id));
        }
        let mut b = Batch::default();
        self.write_resolution(&mut b, &cn, &r)?;
        self.commit(b)
    }
}

impl OxigraphBackend {
    fn write_resolution(&self, b: &mut Batch, cn: &NamedNode, r: &ResolutionRecord) -> BResult<()> {
        self.set(b, cn, "status", "resolved")?;
        self.set(b, cn, "res_by", r.by.clone())?;
        if let Some(p) = &r.proposed_by {
            self.set(b, cn, "res_proposed_by", p.clone())?;
        }
        self.set(b, cn, "res_basis", r.basis.clone())?;
        self.set(b, cn, "res_at", r.at.0.to_string())?;
        self.unset(b, cn, "pending")
    }
}

fn hex_bytes(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter().fold(String::new(), |mut o, x| {
        let _ = write!(o, "{x:02x}");
        o
    })
}

#[allow(dead_code, reason = "NamedNodeRef を使う将来の索引のための型の取り込み確認")]
fn _unused(_: NamedNodeRef<'_>) {}
