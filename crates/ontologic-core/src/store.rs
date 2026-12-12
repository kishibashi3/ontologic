//! `Store`: 利用者側が持つ唯一の入口（`docs/library-api.md` §2・§4〜§6・§8）。
//!
//! 不変条件の検査（人の確認・提案者と承認者の分離・出典・状態・衝突）はここに集め、検査済みの値だけを
//! `Backend` に渡す。確定層に書き込む入口は `confirm` だけである。
//!
//! ネイティブの `async fn` in trait は `dyn` にできないため、バックエンドは型引数で持つ（決定の記録 0013）。

use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use oxigraph::model::NamedNode;

use crate::backend::{
    Backend, BackendError, Change, ChangeKind, ChangeSet, Conflict, ConflictGuard, ConflictKind,
    ConflictStatus, ConflictTarget, ExportFormat, FactQuery, LinkFilter, NewConflict, NewLink,
    NewRecord, Proposal, ProposalDecision, ProposalState, RawBasis, RawIdentityLink, RawSource,
    RawStoredFact, RawTerm, Record, ResolutionRecord, RetractFact, RevokeLink,
};
use crate::error::Error;
use crate::model::{
    Actor, ActorId, Approver, Basis, Candidate, ConflictId, Fact, IndividualId, Literal, Location,
    ProposalId, RecordId, Source, Term, VersionNo,
};
use crate::model::{FactKey, Iri, LinkId, SplitPart, SplitSpec, TypeSplitPart, TypeSplitSpec};
use crate::oxigraph_backend::OxigraphBackend;
use crate::view::{
    IdentityLink, IdentityView, Resolution, SourceSelector, SplitPlan, SplitRecord, SplitRule,
    StoredFact, TypeRowCounts, TypeSplitPlan, TypeSplitRecord, TypeSplitRule,
};

/// 衝突の解決の方針。既定は常に `Defer`。
pub trait ConflictPolicy: Send + Sync {
    /// 方針の識別子。解いた主体（`policy:<id>`）として記録に残る。
    fn id(&self) -> String;
    fn assess(&self, c: &Conflict) -> PolicyOutcome;
}

#[derive(Debug, Clone, PartialEq, Eq)]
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

pub struct Store<B: Backend> {
    backend: B,
    policy: Box<dyn ConflictPolicy>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn check_basis(b: &Basis) -> Result<(), Error> {
    match b {
        Basis::Statement(t) if t.trim().is_empty() => Err(Error::EmptyBasis),
        _ => Ok(()),
    }
}

impl Store<OxigraphBackend> {
    /// メモリ内の Oxigraph で開く（既定のバックエンド）。
    ///
    /// # Errors
    /// ストアの生成に失敗したとき。
    pub fn in_memory() -> Result<Self, Error> {
        Ok(Store::with_backend(OxigraphBackend::in_memory()?))
    }

    /// 永続の Oxigraph（RocksDB）で開く。feature `persistent` が要る。
    ///
    /// # Errors
    /// 開けないとき。
    #[cfg(feature = "persistent")]
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, Error> {
        Ok(Store::with_backend(OxigraphBackend::open(path)?))
    }
}

impl<B: Backend> Store<B> {
    #[must_use]
    pub fn with_backend(backend: B) -> Self {
        Store {
            backend,
            policy: Box::new(DeferPolicy),
        }
    }

    #[must_use]
    pub fn with_policy(mut self, p: Box<dyn ConflictPolicy>) -> Self {
        self.policy = p;
        self
    }

    /// 適合試験が `Backend` の契約を直接確かめるための入口。公開 API には出さない。
    pub(crate) fn backend(&self) -> &B {
        &self.backend
    }

    // ---- 記録 ----

    /// # Errors
    /// バックエンドの失敗。
    pub async fn register_record(&self, rec: NewRecord) -> Result<RecordId, Error> {
        Ok(self.backend.put_record(rec).await?)
    }

    /// # Errors
    /// 記録が無いとき `NotFound`。
    pub async fn record(&self, id: &RecordId) -> Result<Record, Error> {
        self.backend
            .record(id)
            .await?
            .ok_or_else(|| Error::NotFound(format!("記録 {}", id.as_str())))
    }

    /// 記録の ID と全出所の対応を返す。各組は一度だけ返す。全文検索の索引の再構築に使う（`docs/library-api.md` §9.3）。
    /// 同じ ID が複数の出所を持つとき、ID は組ごとに現れる（呼ぶ側が ID の重複を除いて `record` で原文を引く）。順序は決めない。
    ///
    /// # Errors
    /// バックエンドの失敗、バックエンドが列挙に対応していないとき。
    pub async fn record_origins(&self) -> Result<Vec<(RecordId, String)>, Error> {
        Ok(self.backend.record_origins().await?)
    }

    /// 出典を発行する。記録が未登録なら `UnknownRecord`。`Source` の値は「この記録は登録されている」証拠になる。
    ///
    /// # Errors
    /// 記録が未登録のとき。
    pub async fn source(&self, rec: &RecordId, at: Location) -> Result<Source, Error> {
        if self.backend.record_exists(rec).await? {
            Ok(Source::issue(rec.clone(), at))
        } else {
            Err(Error::UnknownRecord(rec.clone()))
        }
    }

    async fn raw_source(&self, s: &RawSource) -> Result<Source, Error> {
        self.source(&s.record, s.location()?).await
    }

    async fn basis(&self, b: RawBasis) -> Result<Basis, Error> {
        Ok(match b {
            RawBasis::Source(s) => Basis::Source(self.raw_source(&s).await?),
            RawBasis::Statement(t) => Basis::Statement(t),
        })
    }

    // ---- 提案層 ----

    /// 提案を出す。提案は版を進めない。AI の抽出結果はここに入り、人の `confirm` を待つ。
    ///
    /// # Errors
    /// 空の提案、空の根拠、自分自身への接続、型の定義の主語の不一致。
    pub async fn propose(
        &self,
        by: &Actor,
        candidates: Vec<Candidate>,
    ) -> Result<ProposalId, Error> {
        validate_candidates(&candidates)?;
        Ok(self.backend.put_proposal(by.id.clone(), candidates).await?)
    }

    /// 提案者が確定前に下げる。
    ///
    /// # Errors
    /// 提案者でないとき `NotProposer`、`Open` でないとき `ProposalNotOpen`。
    pub async fn withdraw(&self, id: ProposalId, by: &Actor) -> Result<(), Error> {
        let p = self.proposal(id).await?;
        if p.proposed_by != by.id {
            return Err(Error::NotProposer);
        }
        self.backend
            .close_proposal(
                id,
                ProposalState::Withdrawn,
                ProposalDecision {
                    by: by.id.clone(),
                    reason: None,
                    at: now(),
                },
            )
            .await?;
        Ok(())
    }

    /// 承認者が却下する。提案者と別の主体でなければならない。
    ///
    /// # Errors
    /// 提案者と同じ主体のとき `SelfApproval`。
    pub async fn reject(&self, id: ProposalId, by: &Approver, reason: Basis) -> Result<(), Error> {
        check_basis(&reason)?;
        let p = self.proposal(id).await?;
        if p.proposed_by == *by.id() {
            return Err(Error::SelfApproval);
        }
        self.backend
            .close_proposal(
                id,
                ProposalState::Rejected,
                ProposalDecision {
                    by: by.id().clone(),
                    reason: Some(reason),
                    at: now(),
                },
            )
            .await?;
        Ok(())
    }

    async fn proposal(&self, id: ProposalId) -> Result<Proposal, Error> {
        self.backend
            .proposal(id)
            .await?
            .ok_or_else(|| Error::NotFound(format!("提案 {}", id.0)))
    }

    /// # Errors
    /// バックエンドの失敗。
    pub async fn proposals(&self, state: ProposalState) -> Result<Vec<Proposal>, Error> {
        Ok(self.backend.proposals(state).await?)
    }

    // ---- 確定層 ----

    /// 提案を確定する。確定層に書き込む唯一の入口。検査（人の確認・分離・出典・状態・衝突）を通して、
    /// 検査済みの `ChangeSet` を `apply` に 1 回で渡す。
    ///
    /// # Errors
    /// 提案者と承認者が同じとき `SelfApproval`、提案が `Open` でないとき `ProposalNotOpen`、
    /// 対象に開いた衝突があるとき `OpenConflict`、同じ事実が確定済みのとき `AlreadyConfirmed` など。何も書かない。
    pub async fn confirm(&self, id: ProposalId, by: &Approver) -> Result<Change, Error> {
        for _ in 0..CONFIRM_RETRIES {
            let p = self.proposal(id).await?;
            if p.state != ProposalState::Open {
                return Err(Error::ProposalNotOpen(id));
            }
            if p.proposed_by == *by.id() {
                return Err(Error::SelfApproval);
            }
            validate_candidates(&p.candidates)?;
            // 版を先に読む。以降の読み取り（分解の検査）は、この版の上で行い、`apply` が同じ版を要求する。
            // 検査と書き込みの間に別の確定が入れば `Stale` で検査からやり直す（原子性）
            let expected = self.backend.version().await?;
            self.check_split_rules(&p.candidates).await?;
            self.check_type_split_additions(&p.candidates).await?;
            let open = self.backend.conflicts(ConflictStatus::Open).await?;
            for candidate in &p.candidates {
                let Candidate::SplitType(sp) = candidate else {
                    continue;
                };
                let target = ConflictTarget::Type(sp.ty.clone());
                if open.iter().any(|c| c.target == target) {
                    return Err(Error::OpenConflict);
                }
            }
            let pending: Vec<ConflictId> = open
                .into_iter()
                .filter(|c| c.pending_proposal == Some(id))
                .map(|c| c.id)
                .collect();
            let at = now();
            let resolution = ResolutionRecord {
                resolved_by: by.id().clone(),
                proposed_by: Some(p.proposed_by.clone()),
                basis: Basis::Statement(format!("提案 {} の確定", id.0)),
                at,
            };
            let mut cs = build_change_set(id, &p.proposed_by, by.id(), at, &p.candidates);
            cs.resolve_conflicts = pending
                .into_iter()
                .map(|c| (c, resolution.clone()))
                .collect();
            match self.backend.apply(cs, expected).await {
                Ok(applied) => return Ok(applied.change),
                Err(BackendError::Stale { .. }) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::Stale)
    }

    /// 分解に関わる検査のうち、`Store` が読んで確かめるもの（元の個体への接続・分解後の書き込み）。
    /// 事実の振り分けの完全さと部分の新しさは、`apply` の中で確かめる（契約 10）。
    async fn check_split_rules(&self, cands: &[Candidate]) -> Result<(), Error> {
        // 同じ提案で取り消す接続
        let revoked: Vec<LinkId> = cands
            .iter()
            .filter_map(|c| match c {
                Candidate::RevokeIdentity { link, .. } => Some(*link),
                _ => None,
            })
            .collect();
        for c in cands {
            let Candidate::Split(sp) = c else { continue };
            // 元の個体に有効な接続があれば、同じ提案で取り消すまで拒む（部分として残す場合も）
            let active = self
                .backend
                .links(
                    LinkFilter {
                        individual: Some(sp.individual.clone()),
                        include_revoked: false,
                    },
                    None,
                )
                .await?;
            let left: Vec<LinkId> = active
                .iter()
                .map(|l| l.id)
                .filter(|id| !revoked.contains(id))
                .collect();
            if !left.is_empty() {
                return Err(Error::SplitHasLinks(left));
            }
            // 取り消した接続の相手と部分をつなぎ直すときは、取り消した接続と同じ根拠を使えない
            for l in active.into_iter().filter(|l| revoked.contains(&l.id)) {
                let other = if l.a == sp.individual { &l.b } else { &l.a };
                let old_basis = self.basis(l.basis).await?;
                for c in cands {
                    let Candidate::ClaimIdentity { a, b, basis } = c else {
                        continue;
                    };
                    let part = if a == other {
                        b
                    } else if b == other {
                        a
                    } else {
                        continue;
                    };
                    if *basis == old_basis
                        && (*part == sp.individual || sp.parts.iter().any(|p| p.id == *part))
                    {
                        return Err(Error::SplitReusedBasis {
                            link: l.id,
                            part: part.clone(),
                        });
                    }
                }
            }
        }
        // 分解された個体（部分として残したものを除く）に、新しい事実・接続を付けない
        enum Add<'a> {
            Fact(&'a Fact),
            Individual(&'a IndividualId),
        }
        let adds: Vec<Add<'_>> = cands
            .iter()
            .flat_map(|c| match c {
                Candidate::AddFact(f) => vec![Add::Fact(f)],
                Candidate::ChangeType(t) => t.add.iter().map(Add::Fact).collect(),
                Candidate::ClaimIdentity { a, b, .. } => {
                    vec![Add::Individual(a), Add::Individual(b)]
                }
                _ => Vec::new(),
            })
            .collect();
        if adds.is_empty() {
            return Ok(());
        }
        // 保存済みの分解に、この提案の分解（元の個体を残さないもの）を足して調べる
        let mut splits: Vec<(IndividualId, Vec<IndividualId>)> = self
            .backend
            .splits(None)
            .await?
            .into_iter()
            .filter(|r| !r.parts.iter().any(|(p, _)| *p == r.individual))
            .map(|r| (r.individual, r.parts.into_iter().map(|(p, _)| p).collect()))
            .collect();
        for c in cands {
            if let Candidate::Split(sp) = c
                && !sp.parts.iter().any(|p| p.id == sp.individual)
            {
                splits.push((
                    sp.individual.clone(),
                    sp.parts.iter().map(|p| p.id.clone()).collect(),
                ));
            }
        }
        for (individual, parts) in splits {
            let x = individual.iri();
            let hit = adds.iter().any(|a| match a {
                Add::Fact(f) => *f.subject() == x || matches!(f.object(), Term::Iri(i) if *i == x),
                Add::Individual(i) => **i == individual,
            });
            if hit {
                return Err(Error::SplitIndividual { individual, parts });
            }
        }
        Ok(())
    }

    async fn check_type_split_additions(&self, candidates: &[Candidate]) -> Result<(), Error> {
        let adds: Vec<_> = candidates
            .iter()
            .flat_map(|c| match c {
                Candidate::AddFact(f) => std::slice::from_ref(f),
                Candidate::ChangeType(change) => change.add.as_slice(),
                _ => &[],
            })
            .collect();
        if adds.is_empty() {
            return Ok(());
        }
        for c in candidates {
            if let Candidate::SplitType(sp) = c {
                if adds.iter().any(|f| f.predicate() == &sp.ty) {
                    return Err(Error::InvalidInput(
                        "分解対象の型は同じ提案で述語に使えない".into(),
                    ));
                }
                check_retired_type(&sp.ty, sp.parts.iter().map(|p| &p.id), &adds)?;
            }
        }
        for record in self.backend.type_splits(None).await? {
            check_retired_type(&record.ty, record.parts.iter().map(|(id, _)| id), &adds)?;
        }
        Ok(())
    }

    // ---- 分解 ----

    /// 分解の記録（誰が・いつ・何を何に割ったか）。`since` より後の版のものを版の順に返す。
    ///
    /// # Errors
    /// バックエンドの失敗、記録が未登録の根拠を読んだとき。
    pub async fn splits(&self, since: Option<VersionNo>) -> Result<Vec<SplitRecord>, Error> {
        let mut out = Vec::new();
        for r in self.backend.splits(since).await? {
            out.push(SplitRecord {
                version: r.version,
                change: r.change,
                individual: r.individual,
                parts: r.parts,
                basis: self.basis(r.basis).await?,
                proposed_by: r.proposed_by,
                decided_by: r.decided_by,
                at: r.at,
            });
        }
        out.sort_by_key(|r| r.version);
        Ok(out)
    }

    /// 分解の記録（誰が・いつ・何を何に割ったか）。`since` より後の版のものを版の順に返す。
    ///
    /// # Errors
    /// バックエンドの失敗、記録が未登録の根拠を読んだとき。
    pub async fn type_splits(
        &self,
        since: Option<VersionNo>,
    ) -> Result<Vec<TypeSplitRecord>, Error> {
        let mut out = Vec::new();
        for r in self.backend.type_splits(since).await? {
            out.push(TypeSplitRecord {
                version: r.version,
                change: r.change,
                ty: r.ty,
                parts: r.parts,
                basis: self.basis(r.basis).await?,
                proposed_by: r.proposed_by,
                decided_by: r.decided_by,
                at: r.at,
            });
        }
        out.sort_by_key(|r| r.version);
        Ok(out)
    }

    /// 出典で振り分けた下書きを返す。読むだけで版を進めない。いまの版で元の個体に付く有効な行
    /// （主語の位置・目的語の位置の両方）を、規則の出典に当てる。出典が 1 つに決まらない行は
    /// `ambiguous`、どの規則にも当たらない行は `unassigned` に載せ、黙って選ばない。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn plan_split(
        &self,
        individual: &IndividualId,
        rules: Vec<SplitRule>,
    ) -> Result<SplitPlan, Error> {
        let x = individual.iri();
        // 目的語の位置の検索口が無いので、全件を読んで絞る（下書きを作るときだけ）
        let rows = self.backend.facts(&FactQuery::default(), None).await?;
        let mut parts: Vec<SplitPart> = Vec::new();
        for r in &rules {
            if !parts.iter().any(|p| p.id == r.part) {
                parts.push(SplitPart {
                    id: r.part.clone(),
                    facts: Vec::new(),
                });
            }
        }
        let mut plan = SplitPlan {
            spec_parts: Vec::new(),
            unassigned: Vec::new(),
            ambiguous: Vec::new(),
        };
        for row in self.stored(rows).await? {
            let f = &row.fact;
            if !(*f.subject() == x || matches!(f.object(), Term::Iri(i) if *i == x)) {
                continue;
            }
            let mut hits: Vec<IndividualId> = Vec::new();
            for r in &rules {
                if source_matches(&r.source, f.source()) && !hits.contains(&r.part) {
                    hits.push(r.part.clone());
                }
            }
            match hits.len() {
                0 => plan.unassigned.push(row.key),
                1 => {
                    if let Some(p) = parts.iter_mut().find(|p| p.id == hits[0]) {
                        p.facts.push(row.key);
                    }
                }
                _ => plan.ambiguous.push((row.key, hits)),
            }
        }
        plan.spec_parts = parts;
        Ok(plan)
    }

    /// 型の分解案を出典で振り分け、移る行の件数を種類別に返す。
    ///
    /// # Errors
    /// 対象が有効な事実で確認できるクラスでないとき、部分の IRI の形式が合わないとき、
    /// またはバックエンドの失敗。
    pub async fn plan_split_type(
        &self,
        ty: &Iri,
        rules: Vec<TypeSplitRule>,
    ) -> Result<TypeSplitPlan, Error> {
        check_class_iri(ty)?;
        let rows = self.backend.facts(&FactQuery::default(), None).await?;
        if rows.iter().any(|row| &row.predicate == ty)
            || !rows.iter().any(|row| class_evidence(row, ty))
        {
            return Err(BackendError::InvalidTypeSplit.into());
        }
        let mut plan = TypeSplitPlan {
            spec_parts: Vec::new(),
            unassigned: Vec::new(),
            ambiguous: Vec::new(),
            moved: TypeRowCounts::default(),
        };
        for rule in &rules {
            check_type_part(ty, &rule.part)?;
            if !plan.spec_parts.iter().any(|part| part.id == rule.part) {
                plan.spec_parts.push(TypeSplitPart {
                    id: rule.part.clone(),
                    facts: Vec::new(),
                });
            }
        }
        let rows = rows
            .into_iter()
            .filter(|row| raw_involves(row, ty))
            .collect();
        for row in self.stored(rows).await? {
            let mut hits = Vec::new();
            for rule in &rules {
                if source_matches(&rule.source, row.fact.source()) && !hits.contains(&rule.part) {
                    hits.push(rule.part.clone());
                }
            }
            match hits.as_slice() {
                [] => plan.unassigned.push(row.key),
                [id] => {
                    if let Some(part) = plan.spec_parts.iter_mut().find(|part| &part.id == id) {
                        part.facts.push(row.key);
                    }
                    if id != ty {
                        plan.moved.count(ty, &row.fact);
                    }
                }
                _ => plan.ambiguous.push((row.key, hits)),
            }
        }
        Ok(plan)
    }

    // ---- 衝突 ----

    /// 衝突をキューに出す。検出のロジックは持たず、入口とキューを持つ。方針の `assess` は、ここで 1 回だけ呼ぶ。
    ///
    /// # Errors
    /// 方針が同一性の衝突を `AutoResolve` / `Propose` で閉じようとしたとき `PolicyViolation`（衝突はキューに残る）。
    pub async fn open_conflict(&self, c: NewConflict) -> Result<ConflictId, Error> {
        for b in &c.basis {
            check_basis(b)?;
        }
        let id = self.backend.put_conflict(c.clone()).await?;
        // 出したばかりの衝突は、`Open`・未結び付け・解決なしと決まっている。キュー全体を読み直さない
        // （読み直すと、k 件出すのに O(k²) かかる。#12 段 4 の実測）。
        let conflict = Conflict {
            id,
            target: c.target,
            kind: c.kind,
            candidates: c.candidates,
            basis: c.basis,
            status: ConflictStatus::Open,
            resolution: None,
            pending_proposal: None,
            rejected_proposals: Vec::new(),
        };
        self.assess(&conflict).await?;
        Ok(id)
    }

    /// 方針の `assess` を呼び直す、唯一の入口（決定の記録 0020）。却下・取り下げされた提案と同じ候補の
    /// `Propose` は、`Defer` に落とす。
    ///
    /// # Errors
    /// 衝突が `Open` でないとき `ConflictState`。方針が同一性の衝突を閉じようとしたとき `PolicyViolation`。
    pub async fn reassess(&self, id: ConflictId) -> Result<PolicyOutcome, Error> {
        let conflict = self.conflict(id).await?;
        if conflict.status != ConflictStatus::Open {
            return Err(Error::ConflictState(id));
        }
        self.assess(&conflict).await
    }

    async fn assess(&self, conflict: &Conflict) -> Result<PolicyOutcome, Error> {
        let id = conflict.id;
        let identity = conflict.kind == ConflictKind::Identity;
        let actor = || ActorId::new(format!("policy:{}", self.policy.id())).map_err(Error::from);
        let mut outcome = self.policy.assess(conflict);
        match &outcome {
            PolicyOutcome::Defer | PolicyOutcome::Suggest(_) => {}
            PolicyOutcome::AutoResolve(r) => {
                if identity {
                    return Err(Error::PolicyViolation(id));
                }
                check_basis(&r.basis)?;
                self.backend
                    .resolve_conflict(
                        id,
                        ResolutionRecord {
                            resolved_by: actor()?,
                            proposed_by: None,
                            basis: r.basis.clone(),
                            at: now(),
                        },
                        ConflictStatus::Open,
                    )
                    .await?;
            }
            PolicyOutcome::Propose(cands) => {
                if identity {
                    return Err(Error::PolicyViolation(id));
                }
                if self.was_rejected(conflict, cands).await? {
                    outcome = PolicyOutcome::Defer;
                } else {
                    validate_candidates(cands)?;
                    self.backend
                        .put_proposal_attached(actor()?, cands.clone(), id)
                        .await?;
                }
            }
        }
        Ok(outcome)
    }

    /// 同じ候補の提案が、この衝突から却下・取り下げで外されたことがあるか。
    async fn was_rejected(&self, c: &Conflict, cands: &[Candidate]) -> Result<bool, Error> {
        for pid in &c.rejected_proposals {
            if let Some(p) = self.backend.proposal(*pid).await?
                && same_set(&p.candidates, cands)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 人が衝突を解く。誰が何を根拠にかを残す。同時に 2 人が解いたときは後の一方が `ConflictState`。
    ///
    /// # Errors
    /// 衝突が `Open` でない、または提案が結び付いているとき `ConflictState`。
    pub async fn resolve_conflict(
        &self,
        id: ConflictId,
        by: &Approver,
        r: Resolution,
    ) -> Result<(), Error> {
        check_basis(&r.basis)?;
        self.backend
            .resolve_conflict(
                id,
                ResolutionRecord {
                    resolved_by: by.id().clone(),
                    proposed_by: None,
                    basis: r.basis,
                    at: now(),
                },
                ConflictStatus::Open,
            )
            .await?;
        Ok(())
    }

    async fn conflict(&self, id: ConflictId) -> Result<Conflict, Error> {
        for st in [ConflictStatus::Open, ConflictStatus::Resolved] {
            if let Some(c) = self
                .backend
                .conflicts(st)
                .await?
                .into_iter()
                .find(|c| c.id == id)
            {
                return Ok(c);
            }
        }
        Err(Error::NotFound(format!("衝突 {}", id.0)))
    }

    /// # Errors
    /// バックエンドの失敗。
    pub async fn conflicts(&self, status: ConflictStatus) -> Result<Vec<Conflict>, Error> {
        Ok(self.backend.conflicts(status).await?)
    }

    // ---- 読み取り ----

    /// # Errors
    /// バックエンドの失敗。
    pub async fn version(&self) -> Result<VersionNo, Error> {
        Ok(self.backend.version().await?)
    }

    /// 確定層の事実を版つきで読む。`at = None` は最新。過去の版の読み取りはあとから変わらない。
    ///
    /// # Errors
    /// バックエンドの失敗、記録が未登録の出典を読んだとき。
    pub async fn facts(
        &self,
        q: &FactQuery,
        at: Option<VersionNo>,
    ) -> Result<Vec<StoredFact>, Error> {
        self.stored(self.backend.facts(q, at).await?).await
    }

    /// 出典から事実へ（全文検索との接点）。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn facts_by_source(
        &self,
        rec: &RecordId,
        loc: Option<&Location>,
        at: Option<VersionNo>,
    ) -> Result<Vec<StoredFact>, Error> {
        self.stored(self.backend.facts_by_source(rec, loc, at).await?)
            .await
    }

    async fn stored(&self, rows: Vec<RawStoredFact>) -> Result<Vec<StoredFact>, Error> {
        let mut known: HashSet<RecordId> = HashSet::new();
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            if known.insert(r.source.record.clone()) {
                // 記録の登録を確かめる（行ごとでなく記録ごとに 1 回）
                self.raw_source(&r.source).await?;
            }
            let source = Source::issue(r.source.record.clone(), r.source.location()?);
            let object = match r.object {
                RawTerm::Iri(i) => Term::Iri(i),
                RawTerm::Plain(v) => Term::Literal(Literal::Plain(v)),
                RawTerm::Lang { value, lang } => Term::Literal(Literal::Lang { value, lang }),
                RawTerm::Typed { value, datatype } => {
                    Term::Literal(Literal::Typed { value, datatype })
                }
                RawTerm::NoRecord => Term::NoRecord,
            };
            let fact = Fact::new(r.subject, r.predicate, object, source);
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
    /// バックエンドの失敗、記録が未登録の根拠を読んだとき。
    pub async fn links(
        &self,
        filter: LinkFilter,
        at: Option<VersionNo>,
    ) -> Result<Vec<IdentityLink>, Error> {
        let mut out = Vec::new();
        for l in self.backend.links(filter, at).await? {
            out.push(self.link_from_raw(l).await?);
        }
        Ok(out)
    }

    async fn link_from_raw(&self, l: RawIdentityLink) -> Result<IdentityLink, Error> {
        let revoke_basis = match l.revoke_basis {
            Some(b) => Some(self.basis(b).await?),
            None => None,
        };
        Ok(IdentityLink {
            id: l.id,
            a: l.a,
            b: l.b,
            basis: self.basis(l.basis).await?,
            proposed_by: l.proposed_by,
            decided_by: l.decided_by,
            introduced: l.introduced,
            revoked: l.revoked,
            revoke_basis,
            revoke_proposed_by: l.revoke_proposed_by,
            revoked_by: l.revoked_by,
        })
    }

    /// 名寄せの解決（ライブラリ層の union-find）。有効な接続だけをつなぎ、個体は統合しない。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn identity_view(&self, at: Option<VersionNo>) -> Result<IdentityView, Error> {
        let links = self
            .backend
            .links(
                LinkFilter {
                    individual: None,
                    include_revoked: false,
                },
                at,
            )
            .await?;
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
    pub async fn changes(&self, since: Option<VersionNo>) -> Result<Vec<Change>, Error> {
        Ok(self.backend.changes(since).await?)
    }

    /// 確定層を、出典を落とさない形式で書き出す。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn export(&self, fmt: ExportFormat, at: Option<VersionNo>) -> Result<Vec<u8>, Error> {
        Ok(self.backend.export(fmt, at).await?)
    }

    /// 取り下げ済みの行と取り消した接続を含む書き出し（履歴）。どの行も断定しない。
    ///
    /// # Errors
    /// 保存先の失敗。
    pub async fn export_history(&self, fmt: ExportFormat) -> Result<Vec<u8>, Error> {
        Ok(self.backend.export_history(fmt).await?)
    }
}

/// 集まりとして同じか（順序と重複を問わない）。
fn same_set(a: &[Candidate], b: &[Candidate]) -> bool {
    a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x))
}

fn validate_candidates(cs: &[Candidate]) -> Result<(), Error> {
    if cs.is_empty() {
        return Err(Error::EmptyProposal);
    }
    cs.iter().try_for_each(validate_candidate)?;
    validate_splits_together(cs)?;
    validate_type_splits_together(cs)
}

/// 同じ提案の中の分解どうしの検査。元の個体の重複、部分の重複、
/// ある分解の部分が別の分解の元の個体になる形は、個体を黙って一つにまとめるので拒む。
fn validate_splits_together(cs: &[Candidate]) -> Result<(), Error> {
    let splits: Vec<&SplitSpec> = cs
        .iter()
        .filter_map(|c| match c {
            Candidate::Split(sp) => Some(sp),
            _ => None,
        })
        .collect();
    let bad = |m: &str| Err(Error::InvalidInput(format!("分解: {m}")));
    let mut originals = HashSet::new();
    let mut parts = HashSet::new();
    for sp in &splits {
        if !originals.insert(&sp.individual) {
            return bad("同じ提案で同じ個体を 2 回分解している");
        }
        for p in &sp.parts {
            // 元の個体を部分として残すのは、その分解の中だけで許す
            if p.id != sp.individual && !parts.insert(&p.id) {
                return bad("別の分解と同じ部分を使っている");
            }
        }
    }
    for sp in &splits {
        for p in &sp.parts {
            if p.id != sp.individual && originals.contains(&p.id) {
                return bad("部分が、同じ提案で分解される別の個体になっている");
            }
        }
    }
    Ok(())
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
            if a == b { Err(Error::SelfLink) } else { Ok(()) }
        }
        Candidate::RevokeIdentity { basis, .. } => check_basis(basis),
        Candidate::Split(sp) => validate_split(sp),
        Candidate::SplitType(sp) => validate_type_split(sp),
    }
}

/// 分解の形の検査（保存先を読まずにわかるもの）。
fn validate_split(sp: &SplitSpec) -> Result<(), Error> {
    check_basis(&sp.basis)?;
    let bad = |m: &str| Err(Error::InvalidInput(format!("分解: {m}")));
    if sp.parts.len() < 2 {
        return bad("部分は 2 つ以上");
    }
    let x = sp.individual.iri();
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    for p in &sp.parts {
        if !ids.insert(&p.id) {
            return bad("部分の個体が重複している");
        }
        if p.facts.is_empty() {
            return bad("事実のない部分がある");
        }
        for k in &p.facts {
            if !keys.insert(k) {
                return bad("同じ事実が 2 つの部分に入っている");
            }
            let f = k.fact();
            if !(*f.subject() == x || matches!(f.object(), Term::Iri(i) if *i == x)) {
                return bad("元の個体に付いていない事実が入っている");
            }
        }
    }
    Ok(())
}

fn build_change_set(
    proposal: ProposalId,
    proposed_by: &ActorId,
    decided_by: &ActorId,
    at: u64,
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
        splits: Vec::new(),
        type_splits: Vec::new(),
        resolve_conflicts: Vec::new(),
        guards: Vec::new(),
    };
    let kind = |k: ChangeKind, kinds: &mut Vec<ChangeKind>| {
        if !kinds.contains(&k) {
            kinds.push(k);
        }
    };
    for c in candidates {
        match c {
            Candidate::Split(sp) => {
                kind(ChangeKind::Split, &mut cs.kinds);
                expand_split(sp, &mut cs);
            }
            Candidate::SplitType(sp) => {
                kind(ChangeKind::SplitType, &mut cs.kinds);
                for part in &sp.parts {
                    move_split_rows(&sp.ty, &part.id, &part.facts, &sp.basis, &mut cs);
                }
                cs.type_splits.push(sp.clone());
                cs.guards.push(ConflictGuard {
                    target: ConflictTarget::Type(sp.ty.clone()),
                    kind: None,
                });
            }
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

/// 分解を、事実の取り下げと足し直し・系譜の記録・元の個体への前提に展開する。
/// 元の個体を部分として残すとき、その部分の事実は取り下げない。目的語の位置の事実も、
/// 主語と目的語の両方が元の個体の行も、同じ部分の IRI に置き換える（片方だけの置き換えはしない）。
fn expand_split(sp: &SplitSpec, cs: &mut ChangeSet) {
    let x = sp.individual.iri();
    for part in &sp.parts {
        move_split_rows(&x, &part.id.iri(), &part.facts, &sp.basis, cs);
    }
    cs.splits.push(sp.clone());
    // 元の個体に開いた衝突があれば、種別を問わず止める
    cs.guards.push(ConflictGuard {
        target: ConflictTarget::Individual(sp.individual.clone()),
        kind: None,
    });
}

fn move_split_rows(from: &Iri, to: &Iri, facts: &[FactKey], basis: &Basis, cs: &mut ChangeSet) {
    if from == to {
        return;
    }
    for key in facts {
        let f = key.fact();
        // 取り下げの根拠は出典でなければならない。説明の根拠のときは、行自身の出典を置き、
        // 分解の根拠そのものは系譜に残す
        let basis = match basis {
            Basis::Source(s) => s.clone(),
            Basis::Statement(_) => f.source().clone(),
        };
        cs.retract_facts.push(RetractFact {
            key: key.clone(),
            basis,
        });
        cs.add_facts.push(moved_split_fact(f, from, to));
    }
}

pub(crate) fn moved_split_fact(f: &Fact, from: &Iri, to: &Iri) -> Fact {
    let subject = if f.subject() == from { to } else { f.subject() };
    let object = match f.object() {
        Term::Iri(i) if i == from => Term::Iri(to.clone()),
        other => other.clone(),
    };
    Fact::new(
        subject.clone(),
        f.predicate().clone(),
        object,
        f.source().clone(),
    )
}

fn source_matches(selector: &SourceSelector, source: &Source) -> bool {
    match selector {
        SourceSelector::Record(rec) => source.record() == rec,
        SourceSelector::Location(rec, loc) => source.record() == rec && source.location() == loc,
    }
}

pub(crate) fn involves(fact: &Fact, iri: &Iri) -> bool {
    fact.subject() == iri || matches!(fact.object(), Term::Iri(i) if i == iri)
}

fn raw_involves(row: &RawStoredFact, iri: &Iri) -> bool {
    &row.subject == iri || matches!(&row.object, RawTerm::Iri(i) if i == iri)
}

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const SUBCLASS: &str = "http://www.w3.org/2000/01/rdf-schema#subClassOf";
const DOMAIN: &str = "http://www.w3.org/2000/01/rdf-schema#domain";
const RANGE: &str = "http://www.w3.org/2000/01/rdf-schema#range";
const TYPE_PREFIX: &str = "urn:ontologic:type:";

pub(crate) fn class_evidence(row: &RawStoredFact, ty: &Iri) -> bool {
    let predicate = row.predicate.as_str();
    let object = match &row.object {
        RawTerm::Iri(i) => Some(i),
        _ => None,
    };
    (object == Some(ty) && matches!(predicate, RDF_TYPE | SUBCLASS | DOMAIN | RANGE))
        || (&row.subject == ty
            && (ty
                .as_str()
                .strip_prefix(TYPE_PREFIX)
                .is_some_and(|id| !id.trim().is_empty())
                || (predicate == SUBCLASS && object.is_some())
                || (predicate == RDF_TYPE
                    && object.is_some_and(|i| {
                        matches!(
                            i.as_str(),
                            "http://www.w3.org/2000/01/rdf-schema#Class"
                                | "http://www.w3.org/2002/07/owl#Class"
                        )
                    }))))
}

impl TypeRowCounts {
    fn count(&mut self, ty: &Iri, fact: &Fact) {
        let count = match (fact.predicate().as_str(), fact.object()) {
            (RDF_TYPE, Term::Iri(i)) if i == ty && fact.subject() != ty => &mut self.typings,
            (SUBCLASS, Term::Iri(i)) if i == ty && fact.subject() != ty => &mut self.subclasses,
            (DOMAIN, Term::Iri(i)) if i == ty && fact.subject() != ty => &mut self.domains,
            (RANGE, Term::Iri(i)) if i == ty && fact.subject() != ty => &mut self.ranges,
            _ if fact.subject() == ty => &mut self.definitions,
            _ => &mut self.other,
        };
        *count += 1;
    }
}

fn check_class_iri(iri: &Iri) -> Result<(), Error> {
    let excluded = [
        "urn:ontologic:ind:",
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
        "http://www.w3.org/2000/01/rdf-schema#",
        "http://www.w3.org/2002/07/owl#",
        "http://www.w3.org/2001/XMLSchema#",
    ];
    if NamedNode::new(iri.as_str()).is_err()
        || excluded
            .iter()
            .any(|prefix| iri.as_str().starts_with(prefix))
    {
        return Err(BackendError::InvalidTypeSplit.into());
    }
    Ok(())
}

fn check_type_part(ty: &Iri, part: &Iri) -> Result<(), Error> {
    check_class_iri(part)?;
    if ty.as_str().starts_with(TYPE_PREFIX)
        && !part
            .as_str()
            .strip_prefix(TYPE_PREFIX)
            .is_some_and(|id| !id.trim().is_empty())
    {
        return Err(Error::InvalidInput(
            "分解の部分も TypeId 形式の IRI が必要".into(),
        ));
    }
    Ok(())
}

fn check_retired_type<'a>(
    ty: &Iri,
    parts: impl Iterator<Item = &'a Iri>,
    adds: &[&Fact],
) -> Result<(), Error> {
    if adds.iter().any(|f| involves(f, ty)) {
        let parts: Vec<Iri> = parts.cloned().collect();
        if !parts.contains(ty) {
            return Err(Error::SplitType {
                ty: ty.clone(),
                parts,
            });
        }
    }
    Ok(())
}

pub(crate) fn validate_type_split(sp: &TypeSplitSpec) -> Result<(), Error> {
    check_basis(&sp.basis)?;
    check_class_iri(&sp.ty)?;
    let mut parts = HashSet::new();
    if sp.parts.len() < 2 {
        return Err(Error::InvalidInput(
            "型の分解には 2 つ以上の部分が必要".into(),
        ));
    }
    for part in &sp.parts {
        check_type_part(&sp.ty, &part.id)?;
        if !parts.insert(&part.id) || part.facts.is_empty() {
            return Err(Error::InvalidInput(
                "型の分解の部分は重複できず、事実の割り当てが必要".into(),
            ));
        }
        if part.facts.iter().any(|key| !involves(key.fact(), &sp.ty)) {
            return Err(Error::InvalidInput("分解対象の型に付いていない事実".into()));
        }
    }
    Ok(())
}

fn validate_type_splits_together(candidates: &[Candidate]) -> Result<(), Error> {
    let mut targets = HashSet::new();
    let mut parts = HashSet::new();
    let mut keys = HashSet::new();
    for candidate in candidates {
        let Candidate::SplitType(sp) = candidate else {
            continue;
        };
        if !targets.insert(&sp.ty) || sp.parts.iter().any(|part| !parts.insert(&part.id)) {
            return Err(Error::InvalidInput(
                "同じ提案の型の分解で対象または部分が重複している".into(),
            ));
        }
        for key in sp.parts.iter().flat_map(|part| &part.facts) {
            if !keys.insert(key) {
                return Err(Error::InvalidInput(
                    "同じ事実が型の分解で重複している".into(),
                ));
            }
        }
    }
    for candidate in candidates {
        let overlaps = match candidate {
            Candidate::SplitType(sp) => sp
                .parts
                .iter()
                .any(|part| part.id != sp.ty && targets.contains(&part.id)),
            Candidate::Split(sp) => sp
                .parts
                .iter()
                .flat_map(|part| &part.facts)
                .any(|key| keys.contains(key)),
            Candidate::Retract { key, .. } => keys.contains(key),
            Candidate::ChangeType(change) => change.retract.iter().any(|key| keys.contains(key)),
            _ => false,
        };
        if overlaps {
            return Err(Error::InvalidInput(
                "型の分解の部分または事実が別の変更と重複している".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod record_origins_tests {
    use super::*;
    use crate::backend::NewRecord;
    use crate::conformance::block_on;

    #[test]
    fn record_origins_lists_each_pair_once() -> Result<(), Error> {
        let s = Store::in_memory()?;
        let put = |origin: &str, body: &str| {
            block_on(s.register_record(NewRecord {
                body: body.as_bytes().to_vec(),
                origin: origin.into(),
                content_hash: format!("h-{body}"),
            }))
        };
        let a = put("a.txt", "a")?;
        assert_eq!(put("a-alias.txt", "a")?, a);
        // 同じ組の再登録は、組を増やさない
        assert_eq!(put("a.txt", "a")?, a);
        let b = put("b.txt", "b")?;
        let mut got = block_on(s.record_origins())?;
        got.sort_unstable_by(|x, y| x.0.as_str().cmp(y.0.as_str()).then(x.1.cmp(&y.1)));
        let mut want = vec![
            (a.clone(), "a-alias.txt".to_string()),
            (a, "a.txt".to_string()),
            (b, "b.txt".to_string()),
        ];
        want.sort_unstable_by(|x, y| x.0.as_str().cmp(y.0.as_str()).then(x.1.cmp(&y.1)));
        assert_eq!(got, want);
        Ok(())
    }
}
