//! `Store`: 利用者側が持つ唯一の入口（`docs/library-api.md` §2・§4〜§6・§8）。
//!
//! 不変条件の検査（人の確認・提案者と承認者の分離・出典・状態・衝突）はここに集め、検査済みの値だけを
//! `Backend` に渡す。確定層に書き込む入口は `confirm` だけである。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::backend::{
    Backend, ChangeSet, ConflictGuard, NewLink, RetractFact, RevokeLink,
};
use crate::error::Error;
use crate::model::{
    Change, ChangeKind, Conflict, ConflictKind, ConflictStatus, ConflictTarget, FactQuery,
    IdentityLink, IdentityView, LinkFilter, NewConflict, NewRecord, Proposal, ProposalDecision,
    ProposalState, RawConflict, RawLink, RawNewConflict, RawProposal, RawStoredFact, Record,
    Resolution, ResolutionRecord, StoredFact, Timestamp,
};
use crate::oxigraph_backend::OxigraphBackend;
use crate::types::{
    Actor, ActorId, Approver, Basis, Candidate, ConflictId, FactKey, IndividualId, Location,
    ProposalId, RecordId, Source, VersionNo,
};
use crate::wire::{self, Decoder};

/// 衝突の解決の方針。既定は常に `Defer`。
pub trait ConflictPolicy: Send + Sync {
    fn id(&self) -> String;
    fn assess(&self, c: &Conflict) -> PolicyOutcome;
}

pub enum PolicyOutcome {
    /// 人に任せる（キューに残す）
    Defer,
    /// 候補を示す。適用は人
    Suggest(Resolution),
    /// 方針が衝突を閉じる。同一性の衝突では不可（`PolicyViolation`）。確定層の変更を要さない解決だけ
    AutoResolve(Resolution),
    /// 確定層の変更を要する解決。方針が提案を出し、衝突は結び付けて `Open` のまま。同一性の衝突では不可
    Propose(Vec<Candidate>),
}

struct DeferPolicy;

impl ConflictPolicy for DeferPolicy {
    fn id(&self) -> String {
        "defer".into()
    }

    fn assess(&self, _c: &Conflict) -> PolicyOutcome {
        PolicyOutcome::Defer
    }
}

/// 検査と書き込みの間に別の確定が入ったとき（`Stale`）、検査からやり直す回数。
const CONFIRM_RETRIES: usize = 8;

pub struct Store {
    backend: Box<dyn Backend>,
    policy: Box<dyn ConflictPolicy>,
}

fn now() -> Timestamp {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    Timestamp(secs)
}

fn basis_text(b: &Basis) -> String {
    match b {
        Basis::Source(s) => format!("{}#{}", s.record().0, s.location().0),
        Basis::Statement(t) => t.clone(),
    }
}

fn check_basis(b: &Basis) -> Result<(), Error> {
    match b {
        Basis::Statement(t) if t.trim().is_empty() => Err(Error::EmptyBasis),
        _ => Ok(()),
    }
}

impl Store {
    /// メモリ内の Oxigraph で開く（既定のバックエンド）。
    ///
    /// # Errors
    /// ストアの生成に失敗したとき。
    pub fn in_memory() -> Result<Store, Error> {
        Ok(Store::with_backend(Box::new(OxigraphBackend::in_memory()?)))
    }

    /// 永続の Oxigraph（RocksDB）で開く。
    ///
    /// # Errors
    /// 開けないとき。
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Store, Error> {
        Ok(Store::with_backend(Box::new(OxigraphBackend::open(path)?)))
    }

    #[must_use]
    pub fn with_backend(backend: Box<dyn Backend>) -> Store {
        Store {
            backend,
            policy: Box::new(DeferPolicy),
        }
    }

    #[must_use]
    pub fn with_policy(mut self, p: Box<dyn ConflictPolicy>) -> Store {
        self.policy = p;
        self
    }

    /// 適合試験が `Backend` の契約を直接確かめるための入口。公開 API には出さない。
    pub(crate) fn backend(&self) -> &dyn Backend {
        &*self.backend
    }

    fn decoder(&self) -> Decoder<'_> {
        Decoder {
            backend: &*self.backend,
        }
    }

    // ---- 記録 ----

    /// # Errors
    /// バックエンドの失敗。
    pub fn register_record(&self, rec: NewRecord) -> Result<RecordId, Error> {
        Ok(self.backend.put_record(rec)?)
    }

    /// # Errors
    /// 記録が無いとき `NotFound`。
    pub fn record(&self, id: &RecordId) -> Result<Record, Error> {
        self.backend
            .record(id)?
            .ok_or_else(|| Error::NotFound(format!("記録 {}", id.0)))
    }

    /// 出典を発行する。記録が未登録なら `UnknownRecord`。`Source` の値は「この記録は登録されている」証拠になる。
    ///
    /// # Errors
    /// 記録が未登録のとき。
    pub fn source(&self, rec: &RecordId, at: Location) -> Result<Source, Error> {
        self.decoder().source(rec, &at.0)
    }

    // ---- 提案層 ----

    /// 提案を出す。提案は版を進めない。AI の抽出結果はここに入り、人の `confirm` を待つ。
    ///
    /// # Errors
    /// 空の提案、空の根拠、自分自身への接続、型の定義の主語の不一致。
    pub fn propose(&self, by: &Actor, candidates: Vec<Candidate>) -> Result<ProposalId, Error> {
        if candidates.is_empty() {
            return Err(Error::EmptyProposal);
        }
        for c in &candidates {
            validate_candidate(c)?;
        }
        let payload = wire::encode_candidates(&candidates)?;
        Ok(self.backend.put_proposal(by.id.clone(), payload)?)
    }

    /// 提案者が確定前に下げる。
    ///
    /// # Errors
    /// 提案者でないとき `NotProposer`、`Open` でないとき `ProposalNotOpen`。
    pub fn withdraw(&self, id: ProposalId, by: &Actor) -> Result<(), Error> {
        let p = self.raw_proposal(id)?;
        if p.proposed_by != by.id {
            return Err(Error::NotProposer);
        }
        self.backend.close_proposal(
            id,
            ProposalState::Withdrawn,
            ProposalDecision {
                by: by.id.clone(),
                reason: None,
                at: now(),
            },
        )?;
        Ok(())
    }

    /// 承認者が却下する。提案者と別の主体でなければならない。
    ///
    /// # Errors
    /// 提案者と同じ主体のとき `SelfApproval`。
    pub fn reject(&self, id: ProposalId, by: &Approver, reason: Basis) -> Result<(), Error> {
        check_basis(&reason)?;
        let p = self.raw_proposal(id)?;
        if p.proposed_by == *by.id() {
            return Err(Error::SelfApproval);
        }
        self.backend.close_proposal(
            id,
            ProposalState::Rejected,
            ProposalDecision {
                by: by.id().clone(),
                reason: Some(basis_text(&reason)),
                at: now(),
            },
        )?;
        Ok(())
    }

    fn raw_proposal(&self, id: ProposalId) -> Result<RawProposal, Error> {
        self.backend
            .proposal(id)?
            .ok_or_else(|| Error::NotFound(format!("提案 {}", id.0)))
    }

    /// # Errors
    /// バックエンドの失敗、読み戻した出典の記録が未登録のとき。
    pub fn proposals(&self, state: ProposalState) -> Result<Vec<Proposal>, Error> {
        self.backend
            .proposals(state)?
            .into_iter()
            .map(|r| self.proposal_from_raw(r))
            .collect()
    }

    fn proposal_from_raw(&self, r: RawProposal) -> Result<Proposal, Error> {
        Ok(Proposal {
            id: r.id,
            proposed_by: r.proposed_by,
            candidates: self.decoder().candidates(&r.payload)?,
            state: r.state,
            decision: r.decision,
        })
    }

    // ---- 確定層 ----

    /// 提案を確定する。確定層に書き込む唯一の入口。検査（人の確認・分離・出典・状態・衝突）を通して、
    /// 検査済みの `ChangeSet` を `apply` に 1 回で渡す。
    ///
    /// # Errors
    /// 提案者と承認者が同じとき `SelfApproval`、提案が `Open` でないとき `ProposalNotOpen`、
    /// 対象に開いた衝突があるとき `OpenConflict`、同じ事実が確定済みのとき `AlreadyConfirmed` など。何も書かない。
    pub fn confirm(&self, id: ProposalId, by: &Approver) -> Result<Change, Error> {
        for _ in 0..CONFIRM_RETRIES {
            let p = self.raw_proposal(id)?;
            if p.state != ProposalState::Open {
                return Err(Error::ProposalNotOpen(id));
            }
            if p.proposed_by == *by.id() {
                return Err(Error::SelfApproval);
            }
            let candidates = self.decoder().candidates(&p.payload)?;
            for c in &candidates {
                validate_candidate(c)?;
            }
            let pending: Vec<ConflictId> = self
                .backend
                .conflicts(ConflictStatus::Open)?
                .into_iter()
                .filter(|c| c.pending_proposal == Some(id))
                .map(|c| c.id)
                .collect();
            let at = now();
            let resolution = ResolutionRecord {
                by: by.id().0.clone(),
                proposed_by: Some(p.proposed_by.0.clone()),
                basis: format!("提案 {} の確定", id.0),
                at,
            };
            let mut cs = build_change_set(id, &p.proposed_by, by.id(), at, &candidates);
            cs.resolve_conflicts = pending.into_iter().map(|c| (c, resolution.clone())).collect();
            let expected = self.backend.version()?;
            match self.backend.apply(cs, expected) {
                Ok(applied) => return Ok(applied.change),
                Err(crate::error::BackendError::Stale) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::Stale)
    }

    // ---- 衝突 ----

    /// 衝突をキューに出す。検出のロジックは持たず、入口とキューを持つ。方針が閉じてよいかは方針が決める。
    ///
    /// # Errors
    /// 方針が同一性の衝突を `AutoResolve` / `Propose` で閉じようとしたとき `PolicyViolation`（衝突はキューに残る）。
    pub fn open_conflict(&self, c: NewConflict) -> Result<ConflictId, Error> {
        for b in &c.basis {
            check_basis(b)?;
        }
        let payload = wire::encode_conflict_payload(&c.candidates, &c.basis)?;
        let id = self.backend.put_conflict(RawNewConflict {
            target: c.target,
            kind: c.kind,
            payload,
        })?;
        let conflict = self.conflict(id)?;
        let identity = conflict.kind == ConflictKind::Identity;
        match self.policy.assess(&conflict) {
            PolicyOutcome::Defer | PolicyOutcome::Suggest(_) => {}
            PolicyOutcome::AutoResolve(r) => {
                if identity {
                    return Err(Error::PolicyViolation(id));
                }
                check_basis(&r.basis)?;
                self.backend.resolve_conflict(
                    id,
                    ResolutionRecord {
                        by: format!("policy:{}", self.policy.id()),
                        proposed_by: None,
                        basis: basis_text(&r.basis),
                        at: now(),
                    },
                )?;
            }
            PolicyOutcome::Propose(cands) => {
                if identity {
                    return Err(Error::PolicyViolation(id));
                }
                let agent = Actor::agent(format!("policy:{}", self.policy.id()));
                let pid = self.propose(&agent, cands)?;
                self.backend.attach_proposal(id, pid)?;
            }
        }
        Ok(id)
    }

    /// 人が衝突を解く。誰が何を根拠にかを残す。同時に 2 人が解いたときは後の一方が `ConflictState`。
    ///
    /// # Errors
    /// 衝突が `Open` でないとき `ConflictState`。
    pub fn resolve_conflict(
        &self,
        id: ConflictId,
        by: &Approver,
        r: Resolution,
    ) -> Result<(), Error> {
        check_basis(&r.basis)?;
        self.backend.resolve_conflict(
            id,
            ResolutionRecord {
                by: by.id().0.clone(),
                proposed_by: None,
                basis: basis_text(&r.basis),
                at: now(),
            },
        )?;
        Ok(())
    }

    fn conflict(&self, id: ConflictId) -> Result<Conflict, Error> {
        for st in [ConflictStatus::Open, ConflictStatus::Resolved] {
            if let Some(c) = self.backend.conflicts(st)?.into_iter().find(|c| c.id == id) {
                return self.conflict_from_raw(c);
            }
        }
        Err(Error::NotFound(format!("衝突 {}", id.0)))
    }

    fn conflict_from_raw(&self, c: RawConflict) -> Result<Conflict, Error> {
        let (candidates, basis) = self.decoder().conflict_payload(&c.payload)?;
        Ok(Conflict {
            id: c.id,
            target: c.target,
            kind: c.kind,
            candidates,
            basis,
            status: c.status,
            resolution: c.resolution,
            pending_proposal: c.pending_proposal,
        })
    }

    /// # Errors
    /// バックエンドの失敗。
    pub fn conflicts(&self, status: ConflictStatus) -> Result<Vec<Conflict>, Error> {
        self.backend
            .conflicts(status)?
            .into_iter()
            .map(|c| self.conflict_from_raw(c))
            .collect()
    }

    // ---- 読み取り ----

    /// # Errors
    /// バックエンドの失敗。
    pub fn version(&self) -> Result<VersionNo, Error> {
        Ok(self.backend.version()?)
    }

    /// 確定層の事実を版つきで読む。`at = None` は最新。過去の版の読み取りはあとから変わらない。
    ///
    /// # Errors
    /// バックエンドの失敗、記録が未登録の出典を読んだとき。
    pub fn facts(&self, q: &FactQuery, at: Option<VersionNo>) -> Result<Vec<StoredFact>, Error> {
        self.stored(self.backend.facts(q, at)?)
    }

    /// 出典から事実へ（全文検索との接点）。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub fn facts_by_source(
        &self,
        rec: &RecordId,
        loc: Option<&Location>,
        at: Option<VersionNo>,
    ) -> Result<Vec<StoredFact>, Error> {
        self.stored(
            self.backend
                .facts_by_source(rec, loc.map(|l| l.0.as_str()), at)?,
        )
    }

    fn stored(&self, rows: Vec<RawStoredFact>) -> Result<Vec<StoredFact>, Error> {
        let d = self.decoder();
        let mut known: HashSet<RecordId> = HashSet::new();
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            if known.insert(r.source.record.clone()) {
                // 記録の登録を確かめる（行ごとでなく記録ごとに 1 回）
                d.raw_source(&r.source)?;
            }
            let source = Source::issue(r.source.record.clone(), Location(r.source.location));
            let fact = crate::types::Fact::new(r.subject, r.predicate, r.object, source);
            out.push(StoredFact {
                key: fact.key(),
                fact,
                introduced: r.introduced,
                retracted: r.retracted,
                change: r.change,
            });
        }
        Ok(out)
    }

    /// 接続を読む。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub fn links(
        &self,
        filter: LinkFilter,
        at: Option<VersionNo>,
    ) -> Result<Vec<IdentityLink>, Error> {
        self.backend
            .links(filter, at)?
            .into_iter()
            .map(|l| self.link_from_raw(l))
            .collect()
    }

    fn link_from_raw(&self, l: RawLink) -> Result<IdentityLink, Error> {
        let d = self.decoder();
        Ok(IdentityLink {
            id: l.id,
            a: l.a,
            b: l.b,
            basis: d.raw_basis(l.basis)?,
            proposed_by: l.proposed_by,
            decided_by: l.decided_by,
            introduced: l.introduced,
            revoked: l.revoked,
            revoke_basis: l.revoke_basis.map(|b| d.raw_basis(b)).transpose()?,
            revoke_proposed_by: l.revoke_proposed_by,
            revoked_by: l.revoked_by,
        })
    }

    /// 名寄せの解決（ライブラリ層の union-find）。有効な接続だけをつなぎ、個体は統合しない。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub fn identity_view(&self, at: Option<VersionNo>) -> Result<IdentityView, Error> {
        let links = self.backend.links(LinkFilter::Active, at)?;
        let mut parent: BTreeMap<IndividualId, IndividualId> = BTreeMap::new();
        fn find(
            parent: &mut BTreeMap<IndividualId, IndividualId>,
            x: &IndividualId,
        ) -> IndividualId {
            let mut root = x.clone();
            while let Some(p) = parent.get(&root) {
                if *p == root {
                    break;
                }
                root = p.clone();
            }
            parent.insert(x.clone(), root.clone());
            root
        }
        for l in &links {
            for i in [&l.a, &l.b] {
                parent.entry(i.clone()).or_insert_with(|| i.clone());
            }
            let ra = find(&mut parent, &l.a);
            let rb = find(&mut parent, &l.b);
            if ra != rb {
                // 辞書順で小さい方を代表にして、版が同じなら代表も同じにする
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                parent.insert(hi, lo);
            }
        }
        let keys: Vec<IndividualId> = parent.keys().cloned().collect();
        let mut rep = BTreeMap::new();
        for k in keys {
            let r = find(&mut parent, &k);
            rep.insert(k, r);
        }
        Ok(IdentityView::new(rep, links.iter().map(|l| l.id).collect()))
    }

    /// # Errors
    /// バックエンドの失敗。
    pub fn changes(&self, since: Option<VersionNo>) -> Result<Vec<Change>, Error> {
        Ok(self.backend.changes(since)?)
    }

    /// 事実の一覧を `FactKey` から引ける形にする補助（試験用）。
    #[doc(hidden)]
    pub fn active_keys(&self) -> Result<HashMap<String, FactKey>, Error> {
        Ok(self
            .facts(&FactQuery::default(), None)?
            .into_iter()
            .filter(|f| f.retracted.is_none())
            .map(|f| (f.key.canonical(), f.key))
            .collect())
    }
}

fn validate_candidate(c: &Candidate) -> Result<(), Error> {
    match c {
        Candidate::AddFact(_) | Candidate::Retract { .. } => Ok(()),
        Candidate::ChangeType(t) => {
            if t.add.is_empty() && t.retract.is_empty() {
                return Err(Error::EmptyProposal);
            }
            let subject = t.type_id.iri();
            if t.add.iter().any(|f| *f.subject() != subject) {
                return Err(Error::InvalidInput(
                    "型の定義の事実の主語が型の IRI と違う".into(),
                ));
            }
            Ok(())
        }
        Candidate::ClaimIdentity { a, b, basis } => {
            check_basis(basis)?;
            if a == b {
                Err(Error::SelfLink)
            } else {
                Ok(())
            }
        }
        Candidate::RevokeIdentity { basis, .. } => check_basis(basis),
    }
}

fn build_change_set(
    proposal: ProposalId,
    proposed_by: &ActorId,
    decided_by: &ActorId,
    at: Timestamp,
    candidates: &[Candidate],
) -> ChangeSet {
    let mut cs = ChangeSet {
        proposal,
        proposed_by: proposed_by.clone(),
        decided_by: decided_by.clone(),
        at,
        kinds: Vec::new(),
        add_facts: Vec::new(),
        retract_facts: Vec::new(),
        claims: Vec::new(),
        revokes: Vec::new(),
        resolve_conflicts: Vec::new(),
        guards: Vec::new(),
    };
    let mut kind = |k: ChangeKind, kinds: &mut Vec<ChangeKind>| {
        if !kinds.contains(&k) {
            kinds.push(k);
        }
    };
    for c in candidates {
        match c {
            Candidate::AddFact(f) => {
                kind(ChangeKind::Facts, &mut cs.kinds);
                cs.add_facts.push(f.clone());
            }
            Candidate::Retract { key, basis } => {
                kind(ChangeKind::Facts, &mut cs.kinds);
                cs.retract_facts.push(RetractFact {
                    key: key.clone(),
                    basis: basis.clone(),
                });
            }
            Candidate::ChangeType(t) => {
                kind(ChangeKind::TypeChange, &mut cs.kinds);
                cs.add_facts.extend(t.add.iter().cloned());
                cs.retract_facts
                    .extend(t.retract.iter().map(|k| RetractFact {
                        key: k.clone(),
                        basis: t.basis.clone(),
                    }));
            }
            Candidate::ClaimIdentity { a, b, basis } => {
                kind(ChangeKind::IdentityClaim, &mut cs.kinds);
                cs.claims.push(NewLink {
                    a: a.clone(),
                    b: b.clone(),
                    basis: basis.clone(),
                });
                // #42: 接続がつなぐ個体に開いた「同一性」の衝突があれば確定を止める。
                // 属性の食い違いは履歴で、衝突にしない（種別が Identity のものだけが止める）。
                for i in [a, b] {
                    cs.guards.push(ConflictGuard {
                        target: ConflictTarget::Individual(i.clone()),
                        kind: Some(ConflictKind::Identity),
                    });
                }
            }
            Candidate::RevokeIdentity { link, basis } => {
                kind(ChangeKind::IdentityRevoke, &mut cs.kinds);
                cs.revokes.push(RevokeLink {
                    link: *link,
                    basis: basis.clone(),
                });
                // 接続自身への衝突は種別を問わず止める
                cs.guards.push(ConflictGuard {
                    target: ConflictTarget::Link(*link),
                    kind: None,
                });
            }
        }
    }
    cs
}
