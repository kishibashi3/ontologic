//! Oxigraph アダプタ（既定のバックエンド）。
//!
//! 写し方: 事実・提案・変更・接続・衝突・記録を、それぞれ名前つきのノード 1 つに、文字列のプロパティ
//! として持つ（M-A: 事実ごとに行のノードを作り、出典と版をその行に付ける）。RDF-star の三つ組を
//! 目的語・注釈に使う写し方は採らなかった（理由は決定の記録 0022）。この写し方は trait の外に出さない。
//!
//! 排他: 書き込みは `Mutex` で直列にし、1 回の書き込みは Oxigraph の 1 トランザクションに入れる。
//! Oxigraph は同期 API なので、各操作は `await` を挟まずに終わる（メモリ内ストア）。永続ストアで実行器を
//! 塞がないための隔て方（`spawn_blocking` 等）は、永続化を使うときにこのアダプタの側で足す（決定の記録 0013）。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use oxigraph::io::{JsonLdProfileSet, RdfFormat};
use oxigraph::model::vocab::{rdf, xsd};
use oxigraph::model::{
    GraphName, GraphNameRef, Literal as OxLiteral, NamedNode, NamedOrBlankNode,
    NamedOrBlankNodeRef, Quad, Term as OxTerm, TermRef,
};
use oxigraph::store::Store as OxStore;

use crate::backend::{
    AppliedChange, Backend, BackendError, Change, ChangeKind, ChangeSet, Conflict, ConflictKind,
    ConflictStatus, ConflictTarget, ExportFormat, FactQuery, LinkFilter, NewConflict, NewRecord,
    Proposal, ProposalDecision, ProposalState, RawBasis, RawIdentityLink, RawSource,
    RawSplitRecord, RawStoredFact, RawTerm, RawTypeSplitRecord, Record, RecordOrigin,
    ResolutionRecord,
};
use crate::model::{
    ActorId, Basis, Candidate, ChangeId, ConflictId, Fact, FactKey, IndividualId, Iri, LinkId,
    Literal, Location, Namespace, ProposalId, RecordId, Source, Term, TypeSplitSpec, VersionNo,
    pct,
};
use crate::store::{class_evidence, involves, moved_split_fact, validate_type_split};
use crate::wire;

const NS: &str = "urn:ontologic:";
/// 書き出しの語彙。利用者の述語（`NS` の `p:` 以下）と衝突しない名前空間に置く。
const EXPORT_NS: &str = "urn:ontologic:export#";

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

fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter().fold(String::new(), |mut o, x| {
        let _ = write!(o, "{x:02x}");
        o
    })
}

fn unhex(s: &str) -> BResult<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return Err(BackendError::Storage("壊れた 16 進".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(st))
        .collect()
}

fn unhex_str(s: &str) -> BResult<String> {
    String::from_utf8(unhex(s)?).map_err(st)
}

fn num(s: &str) -> BResult<u64> {
    s.parse().map_err(st)
}

fn tail_num(iri: &str) -> u64 {
    iri.rsplit(':')
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// 1 回の書き込み。コミットまで保存先に触れない。
#[derive(Default)]
struct Batch {
    adds: Vec<Quad>,
    dels: Vec<Quad>,
    /// `set` で足した (主語, 述語)。`unset` が、足していない組のときに `adds` を走査しないための索引
    /// （全件の走査を毎回すると、1 回の確定の時間が件数の 2 乗で伸びる。#101）。
    set_keys: HashSet<(String, String)>,
}

type Props = HashMap<String, String>;

pub struct OxigraphBackend {
    store: OxStore,
    write: Mutex<()>,
}

/// 閉じるときに書き込みログ（WAL）を SST へ flush する。flush しないまま閉じると、次の `open` が WAL を再生して
/// 数秒〜数十秒かかる（#120。`Store` 経由・10 万件の最初の開き直しは、修正前 約 18 秒 → 修正後 約 84 ms。oxigraph 直接の 10 万 quad では約 1 秒 → 約 50 ms。docs/backend-eval-result.md §5.6）。
/// flush の分、drop が呼び出し元のスレッドを止める（`Store` 経由・10 万件で約 3.6 s。§5.6）。失敗は無視する（次の `open` が再生で回復する）。
#[cfg(feature = "persistent")]
impl Drop for OxigraphBackend {
    fn drop(&mut self) {
        let _ = self.store.flush();
    }
}

// ---- 値の文字列化 ----

fn ind_str(i: &IndividualId) -> String {
    format!(
        "{}:{}",
        hex(i.namespace().as_str().as_bytes()),
        hex(i.local().as_bytes())
    )
}

fn parse_ind(s: &str) -> BResult<IndividualId> {
    let bad = || BackendError::Storage("個体の保存形が壊れている".into());
    let (ns, local) = s.split_once(':').ok_or_else(bad)?;
    IndividualId::new(
        Namespace::new(unhex_str(ns)?).map_err(st)?,
        unhex_str(local)?,
    )
    .map_err(st)
}

fn target_str(t: &ConflictTarget) -> String {
    match t {
        ConflictTarget::Individual(i) => format!("ind:{}", ind_str(i)),
        ConflictTarget::Fact(k) => format!("fact:{}", k.as_str()),
        ConflictTarget::Link(l) => format!("link:{}", l.0),
        ConflictTarget::Type(t) => format!("type:{}", t.as_str()),
    }
}

fn parse_target(s: &str) -> BResult<ConflictTarget> {
    let bad = || BackendError::Storage("衝突の対象が壊れている".into());
    let (k, v) = s.split_once(':').ok_or_else(bad)?;
    Ok(match k {
        "ind" => ConflictTarget::Individual(parse_ind(v)?),
        "fact" => ConflictTarget::Fact(Iri::new(v).map_err(st)?),
        "link" => ConflictTarget::Link(LinkId(num(v)?)),
        "type" => ConflictTarget::Type(Iri::new(v).map_err(st)?),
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

fn status_str(s: ConflictStatus) -> &'static str {
    match s {
        ConflictStatus::Open => "open",
        ConflictStatus::Resolved => "resolved",
    }
}

fn kinds_str(k: &[ChangeKind]) -> String {
    k.iter()
        .map(|k| match k {
            ChangeKind::Facts => "facts",
            ChangeKind::TypeChange => "type",
            ChangeKind::IdentityClaim => "claim",
            ChangeKind::IdentityRevoke => "revoke",
            ChangeKind::Split => "split",
            ChangeKind::SplitType => "split_type",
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
            "split" => Some(ChangeKind::Split),
            "split_type" => Some(ChangeKind::SplitType),
            _ => None,
        })
        .collect()
}

/// 事実の同一性（主語・述語・目的語・出典）の一意な文字列。長さ接頭で区切る。
fn fact_key_str(f: &Fact) -> String {
    fn part(s: &str) -> String {
        format!("{}:{s}", s.len())
    }
    let obj = match f.object() {
        Term::Iri(i) => format!("I{}", part(i.as_str())),
        Term::Literal(Literal::Plain(v)) => format!("P{}", part(v)),
        Term::Literal(Literal::Lang { value, lang }) => format!("L{}{}", part(value), part(lang)),
        Term::Literal(Literal::Typed { value, datatype }) => {
            format!("T{}{}", part(value), part(datatype.as_str()))
        }
        Term::NoRecord => "N".to_string(),
    };
    format!(
        "{}{}{obj}{}{}",
        part(f.subject().as_str()),
        part(f.predicate().as_str()),
        part(f.source().record().as_str()),
        part(f.source().location().as_str())
    )
}

/// 読んだ行から事実を作る（登録の確かめは書き込み時に済んでいる）。
fn fact_of(r: &RawStoredFact) -> BResult<Fact> {
    let object = match &r.object {
        RawTerm::Iri(i) => Term::Iri(i.clone()),
        RawTerm::Plain(v) => Term::Literal(Literal::Plain(v.clone())),
        RawTerm::Lang { value, lang } => Term::Literal(Literal::Lang {
            value: value.clone(),
            lang: lang.clone(),
        }),
        RawTerm::Typed { value, datatype } => Term::Literal(Literal::Typed {
            value: value.clone(),
            datatype: datatype.clone(),
        }),
        RawTerm::NoRecord => Term::NoRecord,
    };
    Ok(Fact::new(
        r.subject.clone(),
        r.predicate.clone(),
        object,
        Source::issue(r.source.record.clone(), r.source.location().map_err(st)?),
    ))
}

fn raw_basis_of(b: &Basis) -> RawBasis {
    match b {
        Basis::Source(s) => RawBasis::Source(RawSource {
            record: s.record().clone(),
            location: s.location().as_str().to_string(),
        }),
        Basis::Statement(t) => RawBasis::Statement(t.clone()),
    }
}

fn key_node(canonical: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}k:{}", hex(canonical.as_bytes())))
}

fn ids_str(ids: &[ProposalId]) -> String {
    ids.iter()
        .map(|p| p.0.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_ids(s: &str) -> BResult<Vec<ProposalId>> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(|x| num(x).map(ProposalId))
        .collect()
}

impl OxigraphBackend {
    /// # Errors
    /// ストアの生成に失敗したとき。
    pub fn in_memory() -> Result<Self, BackendError> {
        Ok(OxigraphBackend {
            store: OxStore::new().map_err(st)?,
            write: Mutex::new(()),
        })
    }

    /// 永続のストア（RocksDB）を開く。feature `persistent` が要る。
    ///
    /// # Errors
    /// 開けないとき。
    #[cfg(feature = "persistent")]
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, BackendError> {
        Ok(OxigraphBackend {
            store: OxStore::open(path).map_err(st)?,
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
        let prefix = format!("{NS}p:");
        for q in self.store.quads_for_pattern(
            Some(subject),
            None,
            None,
            Some(GraphNameRef::DefaultGraph),
        ) {
            let q = q.map_err(st)?;
            if let (Some(name), OxTerm::Literal(l)) =
                (q.predicate.as_str().strip_prefix(&prefix), q.object)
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
                OxTerm::Literal(l) => Ok(Some(l.value().to_string())),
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
            if let NamedOrBlankNode::NamedNode(n) = q.map_err(st)?.subject {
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
            if let NamedOrBlankNode::NamedNode(n) = q.map_err(st)?.subject {
                out.push(n);
            }
        }
        out.sort_by_key(|n| tail_num(n.as_str()));
        Ok(out)
    }

    fn meta() -> NamedNode {
        node("meta", "0")
    }

    fn counter(&self, name: &str) -> BResult<u64> {
        match self.get(&Self::meta(), name)? {
            Some(v) => num(&v),
            None => Ok(0),
        }
    }

    // ---- 書き込みの部品 ----

    fn set(
        &self,
        b: &mut Batch,
        n: &NamedNode,
        name: &str,
        value: impl Into<String>,
    ) -> BResult<()> {
        self.unset(b, n, name)?;
        b.set_keys
            .insert((n.as_str().to_string(), pred(name).as_str().to_string()));
        b.adds.push(Quad::new(
            n.clone(),
            pred(name),
            OxLiteral::new_simple_literal(value.into()),
            GraphName::DefaultGraph,
        ));
        Ok(())
    }

    /// 採番したばかりのノード（行・接続）への書き込み。既存の値は無いので、ストアを引いて消す手順を飛ばす（#108）。
    /// 前提: 同じ書き込みの中で、このノードの同じ述語に後から `set` / `unset` を呼ばない（`set_keys` に載らないので、古い値が残る）。
    fn set_fresh(b: &mut Batch, n: &NamedNode, name: &str, value: impl Into<String>) {
        b.adds.push(Quad::new(
            n.clone(),
            pred(name),
            OxLiteral::new_simple_literal(value.into()),
            GraphName::DefaultGraph,
        ));
    }

    fn unset(&self, b: &mut Batch, n: &NamedNode, name: &str) -> BResult<()> {
        // 同じ書き込みの中で先に足した値は、足した列から外す
        let p = pred(name);
        if b.set_keys
            .remove(&(n.as_str().to_string(), p.as_str().to_string()))
        {
            let subject: NamedOrBlankNode = n.clone().into();
            b.adds
                .retain(|q| !(q.subject == subject && q.predicate == p));
        }
        let subject_ref: NamedOrBlankNodeRef<'_> = n.into();
        for q in self.store.quads_for_pattern(
            Some(subject_ref),
            Some(p.as_ref()),
            None,
            Some(GraphNameRef::DefaultGraph),
        ) {
            b.dels.push(q.map_err(st)?);
        }
        Ok(())
    }

    fn declare(b: &mut Batch, n: &NamedNode, cls: &str) {
        b.adds.push(Quad::new(
            n.clone(),
            rdf::TYPE,
            class(cls),
            GraphName::DefaultGraph,
        ));
    }

    fn commit(&self, b: Batch) -> BResult<()> {
        let mut tx = self.store.start_transaction().map_err(st)?;
        for q in &b.dels {
            tx.remove(q);
        }
        for q in &b.adds {
            tx.insert(q);
        }
        tx.commit().map_err(st)
    }

    fn write_resolution(&self, b: &mut Batch, cn: &NamedNode, r: &ResolutionRecord) -> BResult<()> {
        self.set(b, cn, "status", "resolved")?;
        self.set(b, cn, "res_by", r.resolved_by.as_str())?;
        match &r.proposed_by {
            Some(p) => self.set(b, cn, "res_proposed_by", p.as_str())?,
            None => self.unset(b, cn, "res_proposed_by")?,
        }
        self.set(b, cn, "res_basis", wire::encode_basis(&r.basis)?)?;
        self.set(b, cn, "res_at", r.at.to_string())?;
        self.unset(b, cn, "pending")
    }

    // ---- 行の読み書き ----

    fn row(&self, n: &NamedNode) -> BResult<RawStoredFact> {
        let p = self.props(n)?;
        let get = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("事実の行に {k} が無い")))
        };
        let object = match get("ot")?.as_str() {
            "i" => RawTerm::Iri(Iri::new(get("ov")?.clone()).map_err(st)?),
            "p" => RawTerm::Plain(get("ov")?.clone()),
            "l" => RawTerm::Lang {
                value: get("ov")?.clone(),
                lang: get("olang")?.clone(),
            },
            "t" => RawTerm::Typed {
                value: get("ov")?.clone(),
                datatype: Iri::new(get("odt")?.clone()).map_err(st)?,
            },
            "n" => RawTerm::NoRecord,
            other => {
                return Err(BackendError::Storage(format!("未知の目的語の種別 {other}")));
            }
        };
        Ok(RawStoredFact {
            subject: Iri::new(get("s")?.clone()).map_err(st)?,
            predicate: Iri::new(get("p")?.clone()).map_err(st)?,
            object,
            source: RawSource {
                record: RecordId::new(get("rec")?.clone()).map_err(st)?,
                location: get("loc")?.clone(),
            },
            introduced: VersionNo(num(get("introduced")?)?),
            retracted: p
                .get("retracted")
                .map(|v| num(v))
                .transpose()?
                .map(VersionNo),
            change: ChangeId(num(get("change")?)?),
        })
    }

    fn visible(r: &RawStoredFact, at: Option<VersionNo>) -> bool {
        match at {
            None => r.retracted.is_none(),
            Some(n) => r.introduced <= n && r.retracted.is_none_or(|x| n < x),
        }
    }

    fn rows_where(
        &self,
        mut nodes: Vec<NamedNode>,
        at: Option<VersionNo>,
    ) -> BResult<Vec<RawStoredFact>> {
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

    fn proposal_from(&self, n: &NamedNode) -> BResult<Proposal> {
        let p = self.props(n)?;
        let state = match p.get("state").map(String::as_str) {
            Some("open") => ProposalState::Open,
            Some("confirmed") => ProposalState::Confirmed,
            Some("withdrawn") => ProposalState::Withdrawn,
            Some("rejected") => ProposalState::Rejected,
            _ => return Err(BackendError::Storage("提案の状態が壊れている".into())),
        };
        let field = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("提案に {k} が無い")))
        };
        let decision = match p.get("dec_by") {
            Some(by) => Some(ProposalDecision {
                by: ActorId::new(by.clone()).map_err(st)?,
                reason: p
                    .get("dec_reason")
                    .map(|s| wire::decode_basis(s))
                    .transpose()?,
                at: p.get("dec_at").map_or(Ok(0), |v| num(v))?,
            }),
            None => None,
        };
        Ok(Proposal {
            id: ProposalId(tail_num(n.as_str())),
            proposed_by: ActorId::new(field("by")?.clone()).map_err(st)?,
            candidates: wire::decode_candidates(field("payload")?)?,
            state,
            decision,
        })
    }

    fn conflict_from(&self, n: &NamedNode) -> BResult<Conflict> {
        let p = self.props(n)?;
        let field = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("衝突に {k} が無い")))
        };
        let status = match field("status")?.as_str() {
            "open" => ConflictStatus::Open,
            "resolved" => ConflictStatus::Resolved,
            _ => return Err(BackendError::Storage("衝突の状態が壊れている".into())),
        };
        let resolution = match p.get("res_by") {
            Some(by) => Some(ResolutionRecord {
                resolved_by: ActorId::new(by.clone()).map_err(st)?,
                proposed_by: p
                    .get("res_proposed_by")
                    .map(|v| ActorId::new(v.clone()).map_err(st))
                    .transpose()?,
                basis: wire::decode_basis(field("res_basis")?)?,
                at: num(field("res_at")?)?,
            }),
            None => None,
        };
        let (candidates, basis) = wire::decode_conflict_payload(field("payload")?)?;
        Ok(Conflict {
            id: ConflictId(tail_num(n.as_str())),
            target: parse_target(field("target")?)?,
            kind: parse_kind(field("kind")?),
            candidates,
            basis,
            status,
            resolution,
            pending_proposal: p
                .get("pending")
                .map(|v| num(v).map(ProposalId))
                .transpose()?,
            rejected_proposals: p
                .get("rejected")
                .map(|v| parse_ids(v))
                .transpose()?
                .unwrap_or_default(),
        })
    }

    fn link_from(&self, n: &NamedNode) -> BResult<RawIdentityLink> {
        let p = self.props(n)?;
        let field = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("接続に {k} が無い")))
        };
        let actor = |s: &String| ActorId::new(s.clone()).map_err(st);
        Ok(RawIdentityLink {
            id: LinkId(tail_num(n.as_str())),
            a: parse_ind(field("a")?)?,
            b: parse_ind(field("b")?)?,
            basis: wire::decode_raw_basis(field("basis")?)?,
            proposed_by: actor(field("proposed_by")?)?,
            decided_by: actor(field("decided_by")?)?,
            introduced: VersionNo(num(field("introduced")?)?),
            revoked: p.get("revoked").map(|v| num(v)).transpose()?.map(VersionNo),
            revoke_basis: p
                .get("revoke_basis")
                .map(|s| wire::decode_raw_basis(s))
                .transpose()?,
            revoke_proposed_by: p.get("revoke_proposed_by").map(&actor).transpose()?,
            revoked_by: p.get("revoked_by").map(&actor).transpose()?,
        })
    }

    // ---- Backend の中身（`await` を挟まない） ----

    fn apply_now(&self, cs: ChangeSet, expected: VersionNo) -> BResult<AppliedChange> {
        let _g = self.lock()?;
        let version = self.counter("version")?;
        if expected.0 != version {
            return Err(BackendError::Stale {
                expected,
                actual: VersionNo(version),
            });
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

        // 出典の記録がこのストアに登録済みであること（規範の核 第 3 項。別のストアが発行した `Source` を通さない）
        let sources = cs
            .add_facts
            .iter()
            .map(Fact::source)
            .chain(cs.retract_facts.iter().map(|r| &r.basis))
            .chain(
                cs.claims
                    .iter()
                    .map(|l| &l.basis)
                    .chain(cs.revokes.iter().map(|r| &r.basis))
                    .chain(cs.splits.iter().map(|s| &s.basis))
                    .chain(cs.type_splits.iter().map(|s| &s.basis))
                    .filter_map(|b| match b {
                        Basis::Source(s) => Some(s),
                        Basis::Statement(_) => None,
                    }),
            );
        for s in sources {
            if !self.exists(&node("record", &hex(s.record().as_str().as_bytes())))? {
                return Err(BackendError::UnknownRecord(s.record().clone()));
            }
        }

        // 型の分解は、この提案で閉じる予定の衝突も検査する。
        if !cs.type_splits.is_empty() || !cs.guards.is_empty() {
            let closing: Vec<String> = cs
                .resolve_conflicts
                .iter()
                .map(|(c, _)| node("conflict", &c.0.to_string()).as_str().to_string())
                .collect();
            let open: Vec<_> = self
                .nodes_with("status", "open")?
                .iter()
                .map(|n| {
                    Ok((
                        self.get(n, "target")?.unwrap_or_default(),
                        self.get(n, "kind")?.unwrap_or_default(),
                        closing.iter().any(|c| c == n.as_str()),
                    ))
                })
                .collect::<BResult<_>>()?;
            for sp in &cs.type_splits {
                let target = ConflictTarget::Type(sp.ty.clone());
                let t = target_str(&target);
                if open.iter().any(|(ot, _, _)| *ot == t) {
                    return Err(BackendError::OpenConflict(target));
                }
            }
            for g in &cs.guards {
                let t = target_str(&g.target);
                let k = g.kind.as_ref().map(kind_str);
                if open.iter().any(|(ot, ok, closes)| {
                    !closes && *ot == t && k.as_ref().is_none_or(|k| k == ok)
                }) {
                    return Err(BackendError::OpenConflict(g.target.clone()));
                }
            }
        }

        if !cs.type_splits.is_empty() {
            let added: HashSet<_> = cs.add_facts.iter().collect();
            let retracted: HashSet<_> = cs.retract_facts.iter().map(|r| &r.key).collect();
            let predicates: HashSet<_> = cs.add_facts.iter().map(Fact::predicate).collect();
            for sp in &cs.type_splits {
                self.validate_type_split_now(sp, &cs.add_facts, &added, &retracted, &predicates)?;
            }
        }

        let change_no = self.counter("seq_change")? + 1;
        let mut row_seq = self.counter("seq_row")?;
        let mut link_seq = self.counter("seq_link")?;
        // 同じ書き込みの中での有効な行（key ノード → 行のノード）
        let mut overlay: HashMap<String, Option<String>> = HashMap::new();
        let active = |this: &Self,
                      overlay: &HashMap<String, Option<String>>,
                      kn: &NamedNode|
         -> BResult<Option<String>> {
            match overlay.get(kn.as_str()) {
                Some(v) => Ok(v.clone()),
                None => this.get(kn, "active"),
            }
        };

        // 取り下げ（先に処理し、同じ提案の中で取り下げて足し直せるようにする）
        for r in &cs.retract_facts {
            let kn = key_node(&fact_key_str(r.key.fact()));
            let Some(row_iri) = active(self, &overlay, &kn)? else {
                return Err(BackendError::NotFound("取り下げる有効な事実".into()));
            };
            let row = NamedNode::new_unchecked(row_iri);
            self.set(&mut b, &row, "retracted", new_version.to_string())?;
            self.set(
                &mut b,
                &row,
                "retract_basis",
                format!(
                    "{}#{}",
                    r.basis.record().as_str(),
                    r.basis.location().as_str()
                ),
            )?;
            self.unset(&mut b, &kn, "active")?;
            overlay.insert(kn.as_str().to_string(), None);
        }
        for f in &cs.add_facts {
            let kn = key_node(&fact_key_str(f));
            if active(self, &overlay, &kn)?.is_some() {
                return Err(BackendError::AlreadyConfirmed);
            }
            row_seq += 1;
            let row = node("row", &row_seq.to_string());
            Self::declare(&mut b, &row, "Row");
            Self::set_fresh(&mut b, &row, "s", f.subject().as_str());
            Self::set_fresh(&mut b, &row, "p", f.predicate().as_str());
            match f.object() {
                Term::Iri(i) => {
                    Self::set_fresh(&mut b, &row, "ot", "i");
                    Self::set_fresh(&mut b, &row, "ov", i.as_str());
                }
                Term::Literal(Literal::Plain(v)) => {
                    Self::set_fresh(&mut b, &row, "ot", "p");
                    Self::set_fresh(&mut b, &row, "ov", v.clone());
                }
                Term::Literal(Literal::Lang { value, lang }) => {
                    Self::set_fresh(&mut b, &row, "ot", "l");
                    Self::set_fresh(&mut b, &row, "ov", value.clone());
                    Self::set_fresh(&mut b, &row, "olang", lang.clone());
                }
                Term::Literal(Literal::Typed { value, datatype }) => {
                    Self::set_fresh(&mut b, &row, "ot", "t");
                    Self::set_fresh(&mut b, &row, "ov", value.clone());
                    Self::set_fresh(&mut b, &row, "odt", datatype.as_str());
                }
                Term::NoRecord => Self::set_fresh(&mut b, &row, "ot", "n"),
            }
            Self::set_fresh(&mut b, &row, "rec", f.source().record().as_str());
            Self::set_fresh(&mut b, &row, "loc", f.source().location().as_str());
            Self::set_fresh(&mut b, &row, "introduced", new_version.to_string());
            Self::set_fresh(&mut b, &row, "change", change_no.to_string());
            self.set(&mut b, &kn, "active", row.as_str().to_string())?;
            overlay.insert(kn.as_str().to_string(), Some(row.as_str().to_string()));
        }

        // 分解（契約 10）。取り下げと足し直しは上で済んでいる。元の個体に付く有効な行が残らないこと、
        // 部分が新しい個体であることを、同じ書き込みの中で確かめ、系譜の記録を足す
        let mut split_seq = self.counter("seq_split")?;
        for sp in &cs.splits {
            let x = sp.individual.iri();
            for p in sp.parts.iter().filter(|p| p.id != sp.individual) {
                if self.individual_seen_now(&p.id)? {
                    return Err(BackendError::PartExists(p.id.clone()));
                }
            }
            let kept: HashSet<String> = sp
                .parts
                .iter()
                .filter(|p| p.id == sp.individual)
                .flat_map(|p| p.facts.iter())
                .map(|k| fact_key_str(k.fact()))
                .collect();
            for ks in &kept {
                if active(self, &overlay, &key_node(ks))?.is_none() {
                    return Err(BackendError::NotFound("残す有効な事実".into()));
                }
            }
            let involves =
                |f: &Fact| *f.subject() == x || matches!(f.object(), Term::Iri(i) if *i == x);
            let mut remaining = Vec::new();
            let mut nodes = self.nodes_with("s", x.as_str())?;
            nodes.extend(self.nodes_with("ov", x.as_str())?);
            nodes.sort_by_key(|n| tail_num(n.as_str()));
            nodes.dedup();
            for n in nodes {
                let r = self.row(&n)?;
                if r.retracted.is_some() {
                    continue;
                }
                let f = fact_of(&r)?;
                if !involves(&f) {
                    continue;
                }
                let ks = fact_key_str(&f);
                // 同じ書き込みで取り下げる行は、残らない
                if matches!(overlay.get(key_node(&ks).as_str()), Some(None)) || kept.contains(&ks) {
                    continue;
                }
                remaining.push(f.key());
            }
            // 同じ提案で足す行（保存先にまだ無い）も、元の個体に付けない
            for f in cs.add_facts.iter().filter(|f| involves(f)) {
                if !kept.contains(&fact_key_str(f)) {
                    remaining.push(f.key());
                }
            }
            if !remaining.is_empty() {
                return Err(BackendError::SplitIncomplete(remaining));
            }
            split_seq += 1;
            let sn = node("split", &split_seq.to_string());
            Self::declare(&mut b, &sn, "Split");
            Self::set_fresh(&mut b, &sn, "individual", ind_str(&sp.individual));
            Self::set_fresh(&mut b, &sn, "version", new_version.to_string());
            Self::set_fresh(&mut b, &sn, "change", change_no.to_string());
            Self::set_fresh(
                &mut b,
                &sn,
                "parts",
                sp.parts
                    .iter()
                    .map(|p| format!("{}={}", ind_str(&p.id), p.facts.len()))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            Self::set_fresh(&mut b, &sn, "basis", wire::encode_basis(&sp.basis)?);
            Self::set_fresh(&mut b, &sn, "proposed_by", cs.proposed_by.as_str());
            Self::set_fresh(&mut b, &sn, "decided_by", cs.decided_by.as_str());
            Self::set_fresh(&mut b, &sn, "at", cs.at.to_string());
        }

        for sp in &cs.type_splits {
            split_seq += 1;
            let sn = node("type_split", &split_seq.to_string());
            Self::declare(&mut b, &sn, "TypeSplit");
            Self::set_fresh(&mut b, &sn, "ty", sp.ty.as_str());
            Self::set_fresh(&mut b, &sn, "version", new_version.to_string());
            Self::set_fresh(&mut b, &sn, "change", change_no.to_string());
            Self::set_fresh(
                &mut b,
                &sn,
                "parts",
                serde_json::to_string(
                    &sp.parts
                        .iter()
                        .map(|p| (p.id.as_str(), p.facts.len()))
                        .collect::<Vec<_>>(),
                )
                .map_err(st)?,
            );
            Self::set_fresh(&mut b, &sn, "basis", wire::encode_basis(&sp.basis)?);
            Self::set_fresh(&mut b, &sn, "proposed_by", cs.proposed_by.as_str());
            Self::set_fresh(&mut b, &sn, "decided_by", cs.decided_by.as_str());
            Self::set_fresh(&mut b, &sn, "at", cs.at.to_string());
        }

        // 接続の確定（採番は apply が行う）
        let mut new_links = Vec::new();
        for c in &cs.claims {
            link_seq += 1;
            let ln = node("link", &link_seq.to_string());
            Self::declare(&mut b, &ln, "Link");
            Self::set_fresh(&mut b, &ln, "a", ind_str(&c.a));
            Self::set_fresh(&mut b, &ln, "b", ind_str(&c.b));
            Self::set_fresh(&mut b, &ln, "basis", wire::encode_basis(&c.basis)?);
            Self::set_fresh(&mut b, &ln, "proposed_by", cs.proposed_by.as_str());
            Self::set_fresh(&mut b, &ln, "decided_by", cs.decided_by.as_str());
            Self::set_fresh(&mut b, &ln, "introduced", new_version.to_string());
            new_links.push(LinkId(link_seq));
        }
        let mut revoked_now: Vec<LinkId> = Vec::new();
        for r in &cs.revokes {
            let ln = node("link", &r.link.0.to_string());
            if !self.exists(&ln)? {
                return Err(BackendError::NotFound(format!("接続 {}", r.link.0)));
            }
            if self.get(&ln, "revoked")?.is_some() || revoked_now.contains(&r.link) {
                return Err(BackendError::AlreadyRevoked(r.link));
            }
            revoked_now.push(r.link);
            self.set(&mut b, &ln, "revoked", new_version.to_string())?;
            self.set(&mut b, &ln, "revoke_basis", wire::encode_basis(&r.basis)?)?;
            // #44: 取り消しにも提案者を残す
            self.set(&mut b, &ln, "revoke_proposed_by", cs.proposed_by.as_str())?;
            self.set(&mut b, &ln, "revoked_by", cs.decided_by.as_str())?;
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
        self.set(&mut b, &pn, "dec_by", cs.decided_by.as_str())?;
        self.set(&mut b, &pn, "dec_at", cs.at.to_string())?;

        let cn = node("change", &change_no.to_string());
        Self::declare(&mut b, &cn, "Change");
        self.set(&mut b, &cn, "version", new_version.to_string())?;
        self.set(&mut b, &cn, "proposal", cs.proposal.0.to_string())?;
        self.set(&mut b, &cn, "proposed_by", cs.proposed_by.as_str())?;
        self.set(&mut b, &cn, "decided_by", cs.decided_by.as_str())?;
        self.set(&mut b, &cn, "at", cs.at.to_string())?;
        self.set(&mut b, &cn, "kinds", kinds_str(&cs.kinds))?;

        let meta = Self::meta();
        Self::declare(&mut b, &meta, "Meta");
        self.set(&mut b, &meta, "version", new_version.to_string())?;
        self.set(&mut b, &meta, "seq_change", change_no.to_string())?;
        self.set(&mut b, &meta, "seq_row", row_seq.to_string())?;
        self.set(&mut b, &meta, "seq_link", link_seq.to_string())?;
        self.set(&mut b, &meta, "seq_split", split_seq.to_string())?;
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

    fn put_record_now(&self, rec: NewRecord) -> BResult<RecordId> {
        let _g = self.lock()?;
        // 記録の識別子は内容のハッシュ。同じ原文を二度入れても同じ識別子で、二重に持たない。
        let id = RecordId::new(rec.content_hash.clone()).map_err(st)?;
        let n = node("record", &hex(id.as_str().as_bytes()));
        let mut b = Batch::default();
        let path = node("record-path", &hex(rec.origin.as_bytes()));
        self.set(&mut b, &path, "current-record", id.as_str())?;
        if let Some(origin) = self.get(&n, "origin")? {
            if rec.origin != origin {
                b.adds.push(Quad::new(
                    n,
                    pred("record-origin"),
                    OxLiteral::new_simple_literal(rec.origin),
                    GraphName::DefaultGraph,
                ));
            }
            self.commit(b)?;
            return Ok(id);
        }
        Self::declare(&mut b, &n, "Record");
        self.set(&mut b, &n, "id", id.as_str())?;
        self.set(&mut b, &n, "body", hex(&rec.body))?;
        self.set(&mut b, &n, "origin", rec.origin)?;
        self.set(&mut b, &n, "hash", rec.content_hash)?;
        self.commit(b)?;
        Ok(id)
    }

    fn record_now(&self, id: &RecordId) -> BResult<Option<Record>> {
        let n = node("record", &hex(id.as_str().as_bytes()));
        if !self.exists(&n)? {
            return Ok(None);
        }
        let p = self.props(&n)?;
        let field = |k: &str| -> BResult<&String> {
            p.get(k)
                .ok_or_else(|| BackendError::Storage(format!("記録に {k} が無い")))
        };
        Ok(Some(Record {
            id: id.clone(),
            body: unhex(field("body")?)?,
            origin: field("origin")?.clone(),
            content_hash: field("hash")?.clone(),
        }))
    }

    // 呼び出し元が書き込みロックを保持する。
    fn record_origins_now(&self) -> BResult<Vec<(RecordId, String)>> {
        let mut origins = Vec::new();
        let predicate = pred("record-origin");
        for node in self.nodes_of("Record")? {
            let field = |name: &str| {
                self.get(&node, name)?
                    .ok_or_else(|| BackendError::Storage(format!("記録に {name} が無い")))
            };
            let id = RecordId::new(field("id")?).map_err(st)?;
            origins.push((id.clone(), field("origin")?));
            for quad in self.store.quads_for_pattern(
                Some((&node).into()),
                Some(predicate.as_ref()),
                None,
                Some(GraphNameRef::DefaultGraph),
            ) {
                let OxTerm::Literal(origin) = quad.map_err(st)?.object else {
                    return Err(BackendError::Storage(
                        "記録の出所が文字列ではありません".into(),
                    ));
                };
                origins.push((id.clone(), origin.value().to_owned()));
            }
        }
        Ok(origins)
    }

    /// 提案のノードを作る書き込みを `b` に足す。`lock` を持っている間だけ呼ぶ。
    fn stage_proposal(
        &self,
        b: &mut Batch,
        by: &ActorId,
        cands: &[Candidate],
    ) -> BResult<ProposalId> {
        let id = self.counter("seq_proposal")? + 1;
        let n = node("proposal", &id.to_string());
        Self::declare(b, &n, "Proposal");
        self.set(b, &n, "by", by.as_str())?;
        self.set(b, &n, "payload", wire::encode_candidates(cands)?)?;
        self.set(b, &n, "state", "open")?;
        let meta = Self::meta();
        Self::declare(b, &meta, "Meta");
        self.set(b, &meta, "seq_proposal", id.to_string())?;
        Ok(ProposalId(id))
    }

    fn put_proposal_now(&self, by: &ActorId, cands: &[Candidate]) -> BResult<ProposalId> {
        let _g = self.lock()?;
        let mut b = Batch::default();
        let id = self.stage_proposal(&mut b, by, cands)?;
        self.commit(b)?;
        Ok(id)
    }

    fn proposal_now(&self, id: ProposalId) -> BResult<Option<Proposal>> {
        let n = node("proposal", &id.0.to_string());
        if !self.exists(&n)? {
            return Ok(None);
        }
        Ok(Some(self.proposal_from(&n)?))
    }

    fn proposals_now(&self, state: ProposalState) -> BResult<Vec<Proposal>> {
        let mut nodes = self.nodes_with("state", state_str(state))?;
        nodes.retain(|n| n.as_str().contains(":e:proposal:"));
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        nodes.iter().map(|n| self.proposal_from(n)).collect()
    }

    fn close_proposal_now(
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
        self.set(&mut b, &n, "dec_by", d.by.as_str())?;
        if let Some(r) = &d.reason {
            self.set(&mut b, &n, "dec_reason", wire::encode_basis(r)?)?;
        }
        self.set(&mut b, &n, "dec_at", d.at.to_string())?;
        // 衝突の結び付けを同じ単位で外し、外した提案を残す（衝突は Open のまま）
        for c in self.nodes_with("pending", &id.0.to_string())? {
            self.unset(&mut b, &c, "pending")?;
            let mut rejected = match self.get(&c, "rejected")? {
                Some(s) => parse_ids(&s)?,
                None => Vec::new(),
            };
            rejected.push(id);
            self.set(&mut b, &c, "rejected", ids_str(&rejected))?;
        }
        self.commit(b)
    }

    fn facts_now(&self, q: &FactQuery, at: Option<VersionNo>) -> BResult<Vec<RawStoredFact>> {
        let nodes = if let Some(s) = &q.subject {
            self.nodes_with("s", s.as_str())?
        } else if let Some(p) = &q.predicate {
            self.nodes_with("p", p.as_str())?
        } else {
            self.nodes_of("Row")?
        };
        let mut rows = self.rows_where(nodes, at)?;
        rows.retain(|r| {
            q.subject.as_ref().is_none_or(|s| *s == r.subject)
                && q.predicate.as_ref().is_none_or(|p| *p == r.predicate)
        });
        Ok(rows)
    }

    fn facts_by_source_now(
        &self,
        rec: &RecordId,
        loc: Option<&Location>,
        at: Option<VersionNo>,
    ) -> BResult<Vec<RawStoredFact>> {
        let mut rows = self.rows_where(self.nodes_with("rec", rec.as_str())?, at)?;
        rows.retain(|r| loc.is_none_or(|l| l.as_str() == r.source.location));
        Ok(rows)
    }

    fn links_now(&self, f: &LinkFilter, at: Option<VersionNo>) -> BResult<Vec<RawIdentityLink>> {
        let mut out = Vec::new();
        for n in self.nodes_of("Link")? {
            let l = self.link_from(&n)?;
            if f.individual
                .as_ref()
                .is_some_and(|i| l.a != *i && l.b != *i)
            {
                continue;
            }
            let ok = match at {
                None => f.include_revoked || l.revoked.is_none(),
                Some(v) => {
                    l.introduced <= v && (f.include_revoked || l.revoked.is_none_or(|r| v < r))
                }
            };
            if ok {
                out.push(l);
            }
        }
        Ok(out)
    }

    fn changes_now(&self, since: Option<VersionNo>) -> BResult<Vec<Change>> {
        let mut out = Vec::new();
        for n in self.nodes_of("Change")? {
            let p = self.props(&n)?;
            let field = |k: &str| -> BResult<&String> {
                p.get(k)
                    .ok_or_else(|| BackendError::Storage(format!("変更に {k} が無い")))
            };
            let version = VersionNo(num(field("version")?)?);
            if since.is_some_and(|s| version <= s) {
                continue;
            }
            out.push(Change {
                id: ChangeId(tail_num(n.as_str())),
                version,
                proposal: ProposalId(num(field("proposal")?)?),
                proposed_by: ActorId::new(field("proposed_by")?.clone()).map_err(st)?,
                decided_by: ActorId::new(field("decided_by")?.clone()).map_err(st)?,
                at: num(field("at")?)?,
                kinds: parse_kinds(field("kinds")?),
            });
        }
        Ok(out)
    }

    /// 取り下げ済みを含めて、この個体が事実の主語・目的語か接続の端になったことがあるか。
    fn individual_seen_now(&self, id: &IndividualId) -> BResult<bool> {
        let x = id.iri();
        if !self.nodes_with("s", x.as_str())?.is_empty() {
            return Ok(true);
        }
        for n in self.nodes_with("ov", x.as_str())? {
            if self.get(&n, "ot")?.as_deref() == Some("i") {
                return Ok(true);
            }
        }
        let s = ind_str(id);
        Ok(!self.nodes_with("a", &s)?.is_empty() || !self.nodes_with("b", &s)?.is_empty())
    }

    fn splits_now(&self, since: Option<VersionNo>) -> BResult<Vec<RawSplitRecord>> {
        let mut out = Vec::new();
        for n in self.nodes_of("Split")? {
            let p = self.props(&n)?;
            let field = |k: &str| -> BResult<&String> {
                p.get(k)
                    .ok_or_else(|| BackendError::Storage(format!("分解の記録に {k} が無い")))
            };
            let version = VersionNo(num(field("version")?)?);
            if since.is_some_and(|s| version <= s) {
                continue;
            }
            let parts = field("parts")?
                .split(',')
                .filter(|x| !x.is_empty())
                .map(|x| {
                    let (i, c) = x
                        .split_once('=')
                        .ok_or_else(|| BackendError::Storage("分解の部分が壊れている".into()))?;
                    Ok((parse_ind(i)?, usize::try_from(num(c)?).map_err(st)?))
                })
                .collect::<BResult<Vec<_>>>()?;
            let actor = |s: &String| ActorId::new(s.clone()).map_err(st);
            out.push(RawSplitRecord {
                id: tail_num(n.as_str()),
                version,
                change: ChangeId(num(field("change")?)?),
                individual: parse_ind(field("individual")?)?,
                parts,
                basis: wire::decode_raw_basis(field("basis")?)?,
                proposed_by: actor(field("proposed_by")?)?,
                decided_by: actor(field("decided_by")?)?,
                at: num(field("at")?)?,
            });
        }
        Ok(out)
    }

    fn rows_involving(&self, iri: &Iri) -> BResult<Vec<RawStoredFact>> {
        let mut nodes = self.nodes_with("s", iri.as_str())?;
        nodes.extend(self.nodes_with("ov", iri.as_str())?);
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        nodes.dedup();
        let mut rows = Vec::new();
        for node in nodes {
            let row = self.row(&node)?;
            if &row.subject == iri || matches!(&row.object, RawTerm::Iri(i) if i == iri) {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    fn validate_type_split_now(
        &self,
        sp: &TypeSplitSpec,
        additions: &[Fact],
        added: &HashSet<&Fact>,
        retracted: &HashSet<&FactKey>,
        predicates: &HashSet<&Iri>,
    ) -> BResult<()> {
        validate_type_split(sp).map_err(|_| BackendError::InvalidTypeSplit)?;
        let rows = self.rows_involving(&sp.ty)?;
        let active: Vec<_> = rows.iter().filter(|row| row.retracted.is_none()).collect();
        if !active.iter().any(|row| class_evidence(row, &sp.ty)) {
            return Err(BackendError::InvalidTypeSplit);
        }
        for node in self.nodes_with("p", sp.ty.as_str())? {
            if self.row(&node)?.retracted.is_none() {
                return Err(BackendError::InvalidTypeSplit);
            }
        }
        for part in sp.parts.iter().filter(|p| p.id != sp.ty) {
            if predicates.contains(&part.id)
                || !self.nodes_with("p", part.id.as_str())?.is_empty()
                || !self.rows_involving(&part.id)?.is_empty()
            {
                return Err(BackendError::TypePartExists(part.id.clone()));
            }
        }
        let mut assigned = HashMap::new();
        for part in &sp.parts {
            for key in &part.facts {
                if assigned.insert(key, &part.id).is_some() {
                    return Err(BackendError::InvalidTypeSplit);
                }
            }
        }
        let mut missing = Vec::new();
        for row in active {
            let key = fact_of(row)?.key();
            match assigned.remove(&key) {
                Some(part) if part == &sp.ty && !retracted.contains(&key) => {}
                Some(part)
                    if part != &sp.ty
                        && retracted.contains(&key)
                        && added.contains(&moved_split_fact(key.fact(), &sp.ty, part)) => {}
                _ => missing.push(key),
            }
        }
        if !missing.is_empty() {
            return Err(BackendError::SplitIncomplete(missing));
        }
        if !assigned.is_empty() {
            return Err(BackendError::NotFound("分解に割り当てた有効な事実".into()));
        }
        let retains_original = sp.parts.iter().any(|p| p.id == sp.ty);
        if predicates.contains(&sp.ty) {
            return Err(BackendError::InvalidTypeSplit);
        }
        let unassigned: Vec<_> = additions
            .iter()
            .filter(|f| !retains_original && involves(f, &sp.ty))
            .map(Fact::key)
            .collect();
        if !unassigned.is_empty() {
            return Err(BackendError::SplitIncomplete(unassigned));
        }
        Ok(())
    }

    fn type_splits_now(&self, since: Option<VersionNo>) -> BResult<Vec<RawTypeSplitRecord>> {
        let mut out = Vec::new();
        for n in self.nodes_of("TypeSplit")? {
            let p = self.props(&n)?;
            let field = |k: &str| -> BResult<&String> {
                p.get(k)
                    .ok_or_else(|| BackendError::Storage(format!("分解の記録に {k} が無い")))
            };
            let version = VersionNo(num(field("version")?)?);
            if since.is_some_and(|s| version <= s) {
                continue;
            }
            let parts = serde_json::from_str::<Vec<(String, usize)>>(field("parts")?)
                .map_err(st)?
                .into_iter()
                .map(|(iri, count)| Ok((Iri::new(iri).map_err(st)?, count)))
                .collect::<BResult<_>>()?;
            let actor = |s: &String| ActorId::new(s.clone()).map_err(st);
            out.push(RawTypeSplitRecord {
                id: tail_num(n.as_str()),
                version,
                change: ChangeId(num(field("change")?)?),
                ty: Iri::new(field("ty")?.clone()).map_err(st)?,
                parts,
                basis: wire::decode_raw_basis(field("basis")?)?,
                proposed_by: actor(field("proposed_by")?)?,
                decided_by: actor(field("decided_by")?)?,
                at: num(field("at")?)?,
            });
        }
        Ok(out)
    }

    fn put_conflict_now(&self, c: &NewConflict) -> BResult<ConflictId> {
        let _g = self.lock()?;
        let id = self.counter("seq_conflict")? + 1;
        let n = node("conflict", &id.to_string());
        let mut b = Batch::default();
        Self::declare(&mut b, &n, "Conflict");
        self.set(&mut b, &n, "target", target_str(&c.target))?;
        self.set(&mut b, &n, "kind", kind_str(&c.kind))?;
        self.set(
            &mut b,
            &n,
            "payload",
            wire::encode_conflict_payload(&c.candidates, &c.basis)?,
        )?;
        self.set(&mut b, &n, "status", "open")?;
        let meta = Self::meta();
        Self::declare(&mut b, &meta, "Meta");
        self.set(&mut b, &meta, "seq_conflict", id.to_string())?;
        self.commit(b)?;
        Ok(ConflictId(id))
    }

    fn conflicts_now(&self, s: ConflictStatus) -> BResult<Vec<Conflict>> {
        let mut nodes = self.nodes_with("status", status_str(s))?;
        nodes.retain(|n| n.as_str().contains(":e:conflict:"));
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        nodes.iter().map(|n| self.conflict_from(n)).collect()
    }

    /// 衝突が `Open` で未結び付けであることを確かめる。
    fn check_attachable(&self, cn: &NamedNode, id: ConflictId) -> BResult<()> {
        if !self.exists(cn)? {
            return Err(BackendError::NotFound(format!("衝突 {}", id.0)));
        }
        if self.get(cn, "status")?.as_deref() != Some("open") || self.get(cn, "pending")?.is_some()
        {
            return Err(BackendError::ConflictState(id));
        }
        Ok(())
    }

    fn attach_proposal_now(&self, id: ConflictId, p: ProposalId) -> BResult<()> {
        let _g = self.lock()?;
        let cn = node("conflict", &id.0.to_string());
        self.check_attachable(&cn, id)?;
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

    fn put_proposal_attached_now(
        &self,
        by: &ActorId,
        cands: &[Candidate],
        id: ConflictId,
    ) -> BResult<ProposalId> {
        let _g = self.lock()?;
        let cn = node("conflict", &id.0.to_string());
        self.check_attachable(&cn, id)?;
        let mut b = Batch::default();
        let pid = self.stage_proposal(&mut b, by, cands)?;
        self.set(&mut b, &cn, "pending", pid.0.to_string())?;
        self.commit(b)?;
        Ok(pid)
    }

    fn resolve_conflict_now(
        &self,
        id: ConflictId,
        r: &ResolutionRecord,
        expected: ConflictStatus,
    ) -> BResult<()> {
        let _g = self.lock()?;
        let cn = node("conflict", &id.0.to_string());
        if !self.exists(&cn)? {
            return Err(BackendError::NotFound(format!("衝突 {}", id.0)));
        }
        // 解くのは Open からだけ。期待する状態が現在と違う、または提案が結び付いていれば書かない（契約 8）
        if expected != ConflictStatus::Open
            || self.get(&cn, "status")?.as_deref() != Some(status_str(expected))
            || self.get(&cn, "pending")?.is_some()
        {
            return Err(BackendError::ConflictState(id));
        }
        let mut b = Batch::default();
        self.write_resolution(&mut b, &cn, r)?;
        self.commit(b)
    }

    fn export_now(&self, fmt: ExportFormat, at: Option<VersionNo>) -> BResult<Vec<u8>> {
        self.export_impl(fmt, at, false)
    }

    /// 取り下げ済みの行と取り消した接続を含む、履歴の書き出し（#22。版を指定しない書き出しは取り下げ済みを含めない）。
    fn export_history_now(&self, fmt: ExportFormat) -> BResult<Vec<u8>> {
        self.export_impl(fmt, None, true)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "書き出しの層ごとの部品を 1 か所で読めるようにする"
    )]
    fn export_impl(
        &self,
        fmt: ExportFormat,
        at: Option<VersionNo>,
        history: bool,
    ) -> BResult<Vec<u8>> {
        // 事実ごとに行のノード（`rdf:Statement`。主張を断定しない）を作り、出典のノードを付ける（#22 提案 1）。
        // 断定の三つ組は、グラフ名で出典を持てる TriG・N-Quads にだけ、出典ごとのグラフに入れる。
        // 層は型（`ConfirmedFact`・`ProposedFact`）と、グラフを持てる形式では名前つきグラフで区別する（提案 2）。
        // `owl:sameAs`・`owl:FunctionalProperty` は出さない（規範の核 第 4 項）。
        let out = OxStore::new().map_err(st)?;
        let named = |s: &str| NamedNode::new(s.to_string()).map_err(st);
        let ont = |s: &str| named(&format!("{EXPORT_NS}{s}"));
        let int = |n: u64| OxLiteral::new_typed_literal(n.to_string(), xsd::INTEGER);
        let text = |s: &str| OxLiteral::new_simple_literal(s);
        let has_graphs = matches!(fmt, ExportFormat::NQuads | ExportFormat::TriG);
        let layer_graph = |layer: &str| -> BResult<GraphName> {
            Ok(if has_graphs {
                GraphName::NamedNode(named(&format!("{NS}layer:{layer}"))?)
            } else {
                GraphName::DefaultGraph
            })
        };
        let add = |g: &GraphName, s: &NamedNode, p: NamedNode, o: OxTerm| {
            out.insert(&Quad::new(s.clone(), p, o, g.clone()))
                .map_err(st)
        };
        let dg = GraphName::DefaultGraph;
        let confirmed = layer_graph("confirmed")?;
        let proposed = layer_graph("proposed")?;
        let term_of = |o: &RawTerm| -> BResult<OxTerm> {
            Ok(match o {
                RawTerm::Iri(i) => named(i.as_str())?.into(),
                RawTerm::Plain(v) => OxLiteral::new_simple_literal(v.clone()).into(),
                RawTerm::Lang { value, lang } => {
                    OxLiteral::new_language_tagged_literal(value.clone(), lang.clone())
                        .map_err(st)?
                        .into()
                }
                RawTerm::Typed { value, datatype } => {
                    OxLiteral::new_typed_literal(value.clone(), named(datatype.as_str())?).into()
                }
                // 「記録なし」は、専用の印の IRI で出す（空リテラル・省略と区別できる。#22 提案 3）
                RawTerm::NoRecord => ont("NoRecord")?.into(),
            })
        };
        let raw_of = |t: &Term| -> RawTerm {
            match t {
                Term::Iri(i) => RawTerm::Iri(i.clone()),
                Term::Literal(Literal::Plain(v)) => RawTerm::Plain(v.clone()),
                Term::Literal(Literal::Lang { value, lang }) => RawTerm::Lang {
                    value: value.clone(),
                    lang: lang.clone(),
                },
                Term::Literal(Literal::Typed { value, datatype }) => RawTerm::Typed {
                    value: value.clone(),
                    datatype: datatype.clone(),
                },
                Term::NoRecord => RawTerm::NoRecord,
            }
        };
        // 出典のノード。記録と位置を、事実ごとに持つ
        let source_node = |g: &GraphName, rec: &str, loc: &str| -> BResult<NamedNode> {
            let src = named(&format!("{NS}source:{}:{}", pct(rec), pct(loc)))?;
            add(g, &src, ont("record")?, text(rec).into())?;
            add(g, &src, ont("location")?, text(loc).into())?;
            Ok(src)
        };
        let basis_of = |g: &GraphName, row: &NamedNode, b: Option<&RawBasis>| -> BResult<()> {
            match b {
                Some(RawBasis::Source(s)) => {
                    let src = source_node(g, s.record.as_str(), &s.location)?;
                    add(g, row, ont("basis")?, src.into())
                }
                Some(RawBasis::Statement(t)) => add(g, row, ont("basis")?, text(t).into()),
                None => Ok(()),
            }
        };

        // 書き出した時点の版（版を指定しなければ、いまの版）。いつの断面かを読み手が知る
        let doc = named(&format!("{NS}e:export"))?;
        let current = VersionNo(self.counter("version")?);
        if let Some(n) = at
            && n > current
        {
            return Err(BackendError::NotFound(format!(
                "版 {} はまだ無い（いまの版は {}）",
                n.0, current.0
            )));
        }
        let as_of = at.unwrap_or(current);
        add(&dg, &doc, rdf::TYPE.into_owned(), ont("Export")?.into())?;
        add(&dg, &doc, ont("asOfVersion")?, int(as_of.0).into())?;
        if history {
            add(
                &dg,
                &doc,
                ont("includesHistory")?,
                OxLiteral::from(true).into(),
            )?;
        }
        // 型の排他の宣言。同一性は導かない
        add(
            &dg,
            &ont("ConfirmedFact")?,
            named("http://www.w3.org/2002/07/owl#disjointWith")?,
            ont("ProposedFact")?.into(),
        )?;

        let mut nodes = self.nodes_of("Row")?;
        nodes.sort_by_key(|n| tail_num(n.as_str()));
        for n in nodes {
            let r = self.row(&n)?;
            if !history && !Self::visible(&r, at) {
                continue;
            }
            let object = term_of(&r.object)?;
            let subject = named(r.subject.as_str())?;
            let predicate = named(r.predicate.as_str())?;
            let row = named(&format!("{NS}e:row:{}", tail_num(n.as_str())))?;
            let src = source_node(&confirmed, r.source.record.as_str(), &r.source.location)?;
            let g = &confirmed;
            add(
                g,
                &row,
                rdf::TYPE.into_owned(),
                rdf::STATEMENT.into_owned().into(),
            )?;
            add(
                g,
                &row,
                rdf::TYPE.into_owned(),
                ont("ConfirmedFact")?.into(),
            )?;
            add(g, &row, rdf::SUBJECT.into_owned(), subject.clone().into())?;
            add(
                g,
                &row,
                rdf::PREDICATE.into_owned(),
                predicate.clone().into(),
            )?;
            add(g, &row, rdf::OBJECT.into_owned(), object.clone())?;
            add(g, &row, ont("source")?, src.clone().into())?;
            add(g, &row, ont("introduced")?, int(r.introduced.0).into())?;
            if let Some(v) = r.retracted.filter(|v| at.is_none_or(|n| *v <= n)) {
                add(g, &row, ont("retracted")?, int(v.0).into())?;
            }
            add(g, &row, ont("change")?, int(r.change.0).into())?;
            if matches!(r.object, RawTerm::NoRecord) {
                add(
                    &dg,
                    &ont("NoRecord")?,
                    rdf::TYPE.into_owned(),
                    ont("NoRecordMarker")?.into(),
                )?;
            }
            // 履歴の書き出しは、どの行も断定しない（取り下げ済みを有効に読ませない）
            if has_graphs && !history {
                out.insert(&Quad::new(
                    subject,
                    predicate,
                    object,
                    GraphName::NamedNode(src),
                ))
                .map_err(st)?;
            }
        }

        // 接続。`owl:sameAs` にしない（黙った統合の禁止）。履歴では取り消した接続も出す
        let lf = LinkFilter {
            individual: None,
            include_revoked: history,
        };
        for l in self.links_now(&lf, at)? {
            let ln = named(&format!("{NS}e:link:{}", l.id.0))?;
            let g = &confirmed;
            add(g, &ln, rdf::TYPE.into_owned(), ont("IdentityLink")?.into())?;
            add(g, &ln, ont("a")?, named(l.a.iri().as_str())?.into())?;
            add(g, &ln, ont("b")?, named(l.b.iri().as_str())?.into())?;
            basis_of(g, &ln, Some(&l.basis))?;
            add(g, &ln, ont("introduced")?, int(l.introduced.0).into())?;
            if let Some(v) = l.revoked.filter(|v| at.is_none_or(|n| *v <= n)) {
                add(g, &ln, ont("revoked")?, int(v.0).into())?;
            }
        }

        // 分解の記録（履歴だけ）。系譜は事実ではなく変更の記録なので、事実の型は付けず、断定しない
        if history {
            let g = &confirmed;
            for sp in self.splits_now(None)? {
                let sn = named(&format!("{NS}e:split:{}", sp.id))?;
                add(g, &sn, rdf::TYPE.into_owned(), ont("Split")?.into())?;
                add(
                    g,
                    &sn,
                    ont("individual")?,
                    named(sp.individual.iri().as_str())?.into(),
                )?;
                add(g, &sn, ont("version")?, int(sp.version.0).into())?;
                add(g, &sn, ont("change")?, int(sp.change.0).into())?;
                add(
                    g,
                    &sn,
                    ont("proposedBy")?,
                    text(sp.proposed_by.as_str()).into(),
                )?;
                add(
                    g,
                    &sn,
                    ont("decidedBy")?,
                    text(sp.decided_by.as_str()).into(),
                )?;
                basis_of(g, &sn, Some(&sp.basis))?;
                for (i, (part, moved)) in sp.parts.iter().enumerate() {
                    let pn = named(&format!("{NS}e:split:{}/part:{i}", sp.id))?;
                    add(g, &pn, rdf::TYPE.into_owned(), ont("SplitPart")?.into())?;
                    add(
                        g,
                        &pn,
                        ont("individual")?,
                        named(part.iri().as_str())?.into(),
                    )?;
                    add(g, &pn, ont("moved")?, int(*moved as u64).into())?;
                    add(g, &sn, ont("part")?, pn.into())?;
                }
            }
            for sp in self.type_splits_now(None)? {
                let sn = named(&format!("{NS}e:type-split:{}", sp.id))?;
                add(g, &sn, rdf::TYPE.into_owned(), ont("TypeSplit")?.into())?;
                add(g, &sn, ont("typeIri")?, named(sp.ty.as_str())?.into())?;
                add(g, &sn, ont("version")?, int(sp.version.0).into())?;
                add(g, &sn, ont("change")?, int(sp.change.0).into())?;
                add(
                    g,
                    &sn,
                    ont("proposedBy")?,
                    text(sp.proposed_by.as_str()).into(),
                )?;
                add(
                    g,
                    &sn,
                    ont("decidedBy")?,
                    text(sp.decided_by.as_str()).into(),
                )?;
                basis_of(g, &sn, Some(&sp.basis))?;
                for (i, (part, moved)) in sp.parts.iter().enumerate() {
                    let pn = named(&format!("{NS}e:type-split:{}/part:{i}", sp.id))?;
                    add(g, &pn, rdf::TYPE.into_owned(), ont("TypeSplitPart")?.into())?;
                    add(g, &pn, ont("typeIri")?, named(part.as_str())?.into())?;
                    add(g, &pn, ont("moved")?, int(*moved as u64).into())?;
                    add(g, &sn, ont("part")?, pn.into())?;
                }
            }
        }

        // 提案層。いまの状態の `Open` だけ。提案は版を持たないので、版を指定した書き出しと履歴には出さない。
        // 断定の三つ組は出さない。確定層の `row:<id>` とは別の IRI にする
        if at.is_none() && !history {
            let g = &proposed;
            // 取り消す事実は、型を `ProposedRetraction` にして対象を指す（断定しない）
            let retraction = |rn: &NamedNode, f: &Fact| -> BResult<()> {
                add(
                    g,
                    rn,
                    rdf::TYPE.into_owned(),
                    ont("ProposedRetraction")?.into(),
                )?;
                add(
                    g,
                    rn,
                    ont("targetSubject")?,
                    named(f.subject().as_str())?.into(),
                )?;
                add(
                    g,
                    rn,
                    ont("targetPredicate")?,
                    named(f.predicate().as_str())?.into(),
                )?;
                add(g, rn, ont("targetObject")?, term_of(&raw_of(f.object()))?)
            };
            for p in self.proposals_now(ProposalState::Open)? {
                let pn = named(&format!("{NS}e:proposal:{}", p.id.0))?;
                for (k, c) in p.candidates.iter().enumerate() {
                    let cn = named(&format!("{NS}e:proposal:{}/c:{k}", p.id.0))?;
                    let stmt = |cn: &NamedNode, f: &Fact, cls: &str| -> BResult<()> {
                        let f_obj = term_of(&raw_of(f.object()))?;
                        add(
                            g,
                            cn,
                            rdf::TYPE.into_owned(),
                            rdf::STATEMENT.into_owned().into(),
                        )?;
                        add(g, cn, rdf::TYPE.into_owned(), ont(cls)?.into())?;
                        add(
                            g,
                            cn,
                            rdf::SUBJECT.into_owned(),
                            named(f.subject().as_str())?.into(),
                        )?;
                        add(
                            g,
                            cn,
                            rdf::PREDICATE.into_owned(),
                            named(f.predicate().as_str())?.into(),
                        )?;
                        add(g, cn, rdf::OBJECT.into_owned(), f_obj)?;
                        let src = source_node(
                            g,
                            f.source().record().as_str(),
                            f.source().location().as_str(),
                        )?;
                        add(g, cn, ont("source")?, src.into())?;
                        if matches!(f.object(), Term::NoRecord) {
                            add(
                                &dg,
                                &ont("NoRecord")?,
                                rdf::TYPE.into_owned(),
                                ont("NoRecordMarker")?.into(),
                            )?;
                        }
                        Ok(())
                    };
                    match c {
                        Candidate::AddFact(f) => stmt(&cn, f, "ProposedFact")?,
                        Candidate::ChangeType(t) => {
                            // `c:{k}` は事実ではなく、型の変更の提案の入れ物。型を付けて、事実のノードと区別する
                            add(
                                g,
                                &cn,
                                rdf::TYPE.into_owned(),
                                ont("ProposedTypeChange")?.into(),
                            )?;
                            // 追加する事実ごとに別のノード（混ぜると別々の事実の主語・述語・目的語が 1 つの主張になる）
                            for (j, f) in t.add.iter().enumerate() {
                                let fnode =
                                    named(&format!("{NS}e:proposal:{}/c:{k}/f:{j}", p.id.0))?;
                                stmt(&fnode, f, "ProposedFact")?;
                                add(g, &fnode, ont("proposal")?, pn.clone().into())?;
                                add(
                                    g,
                                    &fnode,
                                    ont("proposedBy")?,
                                    text(p.proposed_by.as_str()).into(),
                                )?;
                                add(g, &fnode, ont("proposalState")?, text("Open").into())?;
                            }
                            for (j, key) in t.retract.iter().enumerate() {
                                let rn = named(&format!("{NS}e:proposal:{}/c:{k}/r:{j}", p.id.0))?;
                                retraction(&rn, key.fact())?;
                                add(g, &rn, ont("proposal")?, pn.clone().into())?;
                                add(
                                    g,
                                    &rn,
                                    ont("proposedBy")?,
                                    text(p.proposed_by.as_str()).into(),
                                )?;
                                add(g, &rn, ont("proposalState")?, text("Open").into())?;
                            }
                        }
                        Candidate::Retract { key, .. } => {
                            retraction(&cn, key.fact())?;
                        }
                        // 提案の段階の同一性の主張は、接続にしない（読み取りではつながない）
                        Candidate::ClaimIdentity { a, b, basis } => {
                            add(
                                g,
                                &cn,
                                rdf::TYPE.into_owned(),
                                ont("ProposedIdentityClaim")?.into(),
                            )?;
                            add(g, &cn, ont("a")?, named(a.iri().as_str())?.into())?;
                            add(g, &cn, ont("b")?, named(b.iri().as_str())?.into())?;
                            basis_of(g, &cn, Some(&raw_basis_of(basis)))?;
                        }
                        // 分解の提案。事実の行は断定せず、部分ごとの件数だけを出す
                        Candidate::Split(sp) => {
                            add(g, &cn, rdf::TYPE.into_owned(), ont("ProposedSplit")?.into())?;
                            add(
                                g,
                                &cn,
                                ont("individual")?,
                                named(sp.individual.iri().as_str())?.into(),
                            )?;
                            basis_of(g, &cn, Some(&raw_basis_of(&sp.basis)))?;
                            for (i, part) in sp.parts.iter().enumerate() {
                                let pn =
                                    named(&format!("{NS}e:proposal:{}/c:{k}/part:{i}", p.id.0))?;
                                add(
                                    g,
                                    &pn,
                                    rdf::TYPE.into_owned(),
                                    ont("ProposedSplitPart")?.into(),
                                )?;
                                add(
                                    g,
                                    &pn,
                                    ont("individual")?,
                                    named(part.id.iri().as_str())?.into(),
                                )?;
                                add(g, &pn, ont("moved")?, int(part.facts.len() as u64).into())?;
                                add(g, &cn, ont("part")?, pn.into())?;
                            }
                        }
                        Candidate::SplitType(sp) => {
                            add(
                                g,
                                &cn,
                                rdf::TYPE.into_owned(),
                                ont("ProposedTypeSplit")?.into(),
                            )?;
                            add(g, &cn, ont("typeIri")?, named(sp.ty.as_str())?.into())?;
                            basis_of(g, &cn, Some(&raw_basis_of(&sp.basis)))?;
                            for (i, part) in sp.parts.iter().enumerate() {
                                let pn =
                                    named(&format!("{NS}e:proposal:{}/c:{k}/part:{i}", p.id.0))?;
                                add(
                                    g,
                                    &pn,
                                    rdf::TYPE.into_owned(),
                                    ont("ProposedTypeSplitPart")?.into(),
                                )?;
                                add(g, &pn, ont("typeIri")?, named(part.id.as_str())?.into())?;
                                add(g, &pn, ont("moved")?, int(part.facts.len() as u64).into())?;
                                add(g, &cn, ont("part")?, pn.into())?;
                            }
                        }
                        Candidate::RevokeIdentity { link, .. } => {
                            add(
                                g,
                                &cn,
                                rdf::TYPE.into_owned(),
                                ont("ProposedIdentityRevoke")?.into(),
                            )?;
                            add(
                                g,
                                &cn,
                                ont("link")?,
                                named(&format!("{NS}e:link:{}", link.0))?.into(),
                            )?;
                        }
                    }
                    add(g, &cn, ont("proposal")?, pn.clone().into())?;
                    add(
                        g,
                        &cn,
                        ont("proposedBy")?,
                        text(p.proposed_by.as_str()).into(),
                    )?;
                    add(g, &cn, ont("proposalState")?, text("Open").into())?;
                }
            }
        }
        let format = match fmt {
            ExportFormat::NQuads => RdfFormat::NQuads,
            ExportFormat::TriG => RdfFormat::TriG,
            ExportFormat::Turtle => RdfFormat::Turtle,
            ExportFormat::JsonLd => RdfFormat::JsonLd {
                profile: JsonLdProfileSet::empty(),
            },
        };
        if has_graphs {
            out.dump_to_writer(format, Vec::new()).map_err(st)
        } else {
            out.dump_graph_to_writer(GraphNameRef::DefaultGraph, format, Vec::new())
                .map_err(st)
        }
    }
}

impl Backend for OxigraphBackend {
    async fn apply(&self, cs: ChangeSet, expected: VersionNo) -> BResult<AppliedChange> {
        self.apply_now(cs, expected)
    }

    async fn put_record(&self, rec: NewRecord) -> BResult<RecordId> {
        self.put_record_now(rec)
    }

    async fn record(&self, id: &RecordId) -> BResult<Option<Record>> {
        self.record_now(id)
    }

    async fn record_exists(&self, id: &RecordId) -> BResult<bool> {
        self.exists(&node("record", &hex(id.as_str().as_bytes())))
    }

    async fn record_origins(&self) -> BResult<Vec<(RecordId, String)>> {
        let _guard = self.lock()?;
        self.record_origins_now()
    }

    async fn record_versions(&self) -> BResult<Vec<RecordOrigin>> {
        let _guard = self.lock()?;
        self.record_origins_now()?
            .into_iter()
            .map(|(id, origin)| {
                let path = node("record-path", &hex(origin.as_bytes()));
                let is_current = self
                    .get(&path, "current-record")?
                    .map(|current| current == id.as_str());
                Ok(RecordOrigin {
                    id,
                    origin,
                    is_current,
                })
            })
            .collect()
    }

    async fn put_proposal(&self, by: ActorId, cands: Vec<Candidate>) -> BResult<ProposalId> {
        self.put_proposal_now(&by, &cands)
    }

    async fn proposal(&self, id: ProposalId) -> BResult<Option<Proposal>> {
        self.proposal_now(id)
    }

    async fn proposals(&self, state: ProposalState) -> BResult<Vec<Proposal>> {
        self.proposals_now(state)
    }

    async fn close_proposal(
        &self,
        id: ProposalId,
        to: ProposalState,
        d: ProposalDecision,
    ) -> BResult<()> {
        self.close_proposal_now(id, to, d)
    }

    async fn version(&self) -> BResult<VersionNo> {
        Ok(VersionNo(self.counter("version")?))
    }

    async fn facts(&self, q: &FactQuery, at: Option<VersionNo>) -> BResult<Vec<RawStoredFact>> {
        self.facts_now(q, at)
    }

    async fn facts_by_source(
        &self,
        rec: &RecordId,
        loc: Option<&Location>,
        at: Option<VersionNo>,
    ) -> BResult<Vec<RawStoredFact>> {
        self.facts_by_source_now(rec, loc, at)
    }

    async fn links(&self, f: LinkFilter, at: Option<VersionNo>) -> BResult<Vec<RawIdentityLink>> {
        self.links_now(&f, at)
    }

    async fn changes(&self, since: Option<VersionNo>) -> BResult<Vec<Change>> {
        self.changes_now(since)
    }

    async fn type_splits(&self, since: Option<VersionNo>) -> BResult<Vec<RawTypeSplitRecord>> {
        self.type_splits_now(since)
    }

    async fn splits(&self, since: Option<VersionNo>) -> BResult<Vec<RawSplitRecord>> {
        self.splits_now(since)
    }

    async fn individual_seen(&self, id: &IndividualId) -> BResult<bool> {
        self.individual_seen_now(id)
    }

    async fn attach_proposal(&self, id: ConflictId, p: ProposalId) -> BResult<()> {
        self.attach_proposal_now(id, p)
    }

    async fn put_proposal_attached(
        &self,
        by: ActorId,
        cands: Vec<Candidate>,
        id: ConflictId,
    ) -> BResult<ProposalId> {
        self.put_proposal_attached_now(&by, &cands, id)
    }

    async fn put_conflict(&self, c: NewConflict) -> BResult<ConflictId> {
        self.put_conflict_now(&c)
    }

    async fn conflicts(&self, st: ConflictStatus) -> BResult<Vec<Conflict>> {
        self.conflicts_now(st)
    }

    async fn resolve_conflict(
        &self,
        id: ConflictId,
        r: ResolutionRecord,
        expected: ConflictStatus,
    ) -> BResult<()> {
        self.resolve_conflict_now(id, &r, expected)
    }

    async fn export(&self, fmt: ExportFormat, at: Option<VersionNo>) -> BResult<Vec<u8>> {
        self.export_now(fmt, at)
    }

    async fn export_history(&self, fmt: ExportFormat) -> BResult<Vec<u8>> {
        self.export_history_now(fmt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conformance::block_on;

    #[test]
    fn put_record_keeps_distinct_origins_per_record() -> BResult<()> {
        let backend = OxigraphBackend::in_memory()?;
        let put = |origin: &str, body: &str| {
            block_on(backend.put_record(NewRecord {
                body: body.as_bytes().to_vec(),
                origin: origin.into(),
                content_hash: body.into(),
            }))
        };

        let first = put("first.txt", "first")?;
        assert_eq!(put("alias.md", "first")?, first);
        assert_eq!(put("first.txt", "first")?, first);
        assert_eq!(put("alias.md", "first")?, first);
        let second = put("first.txt", "second")?;
        assert_ne!(first, second);

        let mut origins = block_on(backend.record_origins())?;
        origins.sort_unstable_by(|a, b| a.0.as_str().cmp(b.0.as_str()).then(a.1.cmp(&b.1)));
        assert_eq!(
            origins,
            vec![
                (first.clone(), "alias.md".into()),
                (first, "first.txt".into()),
                (second, "first.txt".into()),
            ]
        );
        Ok(())
    }

    #[test]
    fn unset_removes_value_set_earlier_in_same_batch() -> BResult<()> {
        let backend = OxigraphBackend::in_memory()?;
        let n = NamedNode::new_unchecked("urn:test:s");
        let other = NamedNode::new_unchecked("urn:test:o");
        let mut b = Batch::default();
        backend.set(&mut b, &n, "active", "1")?;
        backend.set(&mut b, &other, "active", "x")?;
        // 同じ (主語, 述語) を足し直すと、先に足した値は外れて 1 件になる（retain の分岐）
        backend.set(&mut b, &n, "active", "2")?;
        let p = pred("active");
        let mine: Vec<_> = b
            .adds
            .iter()
            .filter(|q| q.subject == NamedOrBlankNode::from(n.clone()) && q.predicate == p)
            .collect();
        assert_eq!(mine.len(), 1);
        // 別の主語の値は残る
        assert_eq!(b.adds.len(), 2);
        // unset すると足した値が消え、索引からも外れる
        backend.unset(&mut b, &n, "active")?;
        assert_eq!(b.adds.len(), 1);
        assert!(b.set_keys.len() == 1);
        Ok(())
    }
}
