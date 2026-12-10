//! バックエンドの境界（`docs/library-api.md` §7）。
//!
//! trait は小さく、検査済みの値だけを受ける。不変条件（出典・分離・人の確認）はバックエンドが
//! 知らなくてよい。ただし `ChangeSet` の前提（開いた衝突が無いこと、提案が `Open` であること、
//! 同じ事実を二重に持たないこと）は、検査と書き込みの間に状況が変わりうるので `apply` が原子的に確かめる。

use crate::error::BackendError;
use crate::model::{
    Change, ChangeKind, ConflictKind, ConflictStatus, ConflictTarget, FactQuery, LinkFilter,
    NewRecord, ProposalDecision, ProposalState, RawConflict, RawLink, RawNewConflict, RawProposal,
    RawStoredFact, Record, ResolutionRecord, Timestamp,
};
use crate::types::{
    ActorId, Basis, ConflictId, Fact, FactKey, LinkId, ProposalId, RecordId, Source, VersionNo,
};

/// 「対象に開いた衝突が無いこと」の前提。`kind` を指定したときは、その種別の衝突だけを数える。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictGuard {
    pub target: ConflictTarget,
    pub kind: Option<ConflictKind>,
}

#[derive(Clone, Debug)]
pub struct NewLink {
    pub a: crate::types::IndividualId,
    pub b: crate::types::IndividualId,
    pub basis: Basis,
}

#[derive(Clone, Debug)]
pub struct RevokeLink {
    pub link: LinkId,
    pub basis: Basis,
}

#[derive(Clone, Debug)]
pub struct RetractFact {
    pub key: FactKey,
    pub basis: Source,
}

/// `Store` が検査したあとに組む 1 回分の確定。`apply` はこれを原子的に書く。
#[derive(Clone, Debug)]
pub struct ChangeSet {
    /// 確定する提案（`Open → Confirmed` を同じ単位で行う）
    pub proposal: ProposalId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: Timestamp,
    pub kinds: Vec<ChangeKind>,
    pub add_facts: Vec<Fact>,
    pub retract_facts: Vec<RetractFact>,
    pub claims: Vec<NewLink>,
    pub revokes: Vec<RevokeLink>,
    /// 提案に結び付いた衝突を同じ単位で閉じる
    pub resolve_conflicts: Vec<(ConflictId, ResolutionRecord)>,
    /// 前提: これらの対象に開いた衝突が無い（破れていれば `OpenConflict`）
    pub guards: Vec<ConflictGuard>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedChange {
    pub change: Change,
    /// 新しく採番した接続（`claims` と同じ順）
    pub links: Vec<LinkId>,
}

/// バックエンドの必須の範囲。契約 1〜9 は `crate::conformance` が確かめる。
pub trait Backend: Send + Sync {
    /// 変更を 1 つの原子的な単位として適用する。成功すれば版がちょうど 1 つ進む。
    ///
    /// `expected` が最新の版と違えば何も書かず `Stale`（契約 3）。同じ単位の中で、提案が `Open` で
    /// あること（契約 8）、前提の衝突が開いていないこと（契約 9）、同じ `FactKey` の有効な行が無いこと
    /// （契約 7）、取り下げ・取り消しの対象が有効なことを確かめる。
    ///
    /// # Errors
    /// 前提が破れたとき・保存に失敗したとき。何も書かない。
    fn apply(&self, cs: ChangeSet, expected: VersionNo) -> Result<AppliedChange, BackendError>;

    fn put_record(&self, rec: NewRecord) -> Result<RecordId, BackendError>;
    fn record(&self, id: &RecordId) -> Result<Option<Record>, BackendError>;

    /// 提案を `Open` で保存する。提案は版を進めない。
    fn put_proposal(&self, by: ActorId, payload: String) -> Result<ProposalId, BackendError>;
    fn proposal(&self, id: ProposalId) -> Result<Option<RawProposal>, BackendError>;
    fn proposals(&self, state: ProposalState) -> Result<Vec<RawProposal>, BackendError>;
    /// `Withdrawn` / `Rejected` への遷移だけを受ける（`Confirmed` は `apply` の中だけ）。
    /// 現在の状態が `Open` でなければ `ProposalNotOpen`。提案に結び付いた衝突の結び付けを同じ単位で外す。
    fn close_proposal(
        &self,
        id: ProposalId,
        to: ProposalState,
        d: ProposalDecision,
    ) -> Result<(), BackendError>;

    fn version(&self) -> Result<VersionNo, BackendError>;
    fn facts(
        &self,
        q: &FactQuery,
        at: Option<VersionNo>,
    ) -> Result<Vec<RawStoredFact>, BackendError>;
    fn facts_by_source(
        &self,
        rec: &RecordId,
        loc: Option<&str>,
        at: Option<VersionNo>,
    ) -> Result<Vec<RawStoredFact>, BackendError>;
    fn links(&self, f: LinkFilter, at: Option<VersionNo>) -> Result<Vec<RawLink>, BackendError>;
    fn changes(&self, since: Option<VersionNo>) -> Result<Vec<Change>, BackendError>;

    fn put_conflict(&self, c: RawNewConflict) -> Result<ConflictId, BackendError>;
    fn conflicts(&self, st: ConflictStatus) -> Result<Vec<RawConflict>, BackendError>;
    /// 衝突に、解決のために出した提案を結び付ける。衝突が `Open` で未結び付け、提案が `Open` でなければ
    /// `ConflictState` / `ProposalNotOpen`（契約 8）。
    fn attach_proposal(&self, id: ConflictId, p: ProposalId) -> Result<(), BackendError>;
    /// 現在の状態が `Open` でなければ `ConflictState`。
    fn resolve_conflict(&self, id: ConflictId, r: ResolutionRecord) -> Result<(), BackendError>;
}
