//! バックエンドの境界（`docs/library-api.md` §7）。
//!
//! trait は小さく、検査済みの値だけを受ける。不変条件（出典・分離・人の確認・衝突）の検査は
//! `Store` の仕事で、バックエンドは「検査済みの変更を原子的に保存する」と「版つきで読む」だけを持つ。
//!
//! 読み取りの戻り値は、`Source` を作れないバックエンドのために生の値（`Raw*`）にする（§3.2）。

use std::fmt;
use std::future::Future;

use crate::model::{
    ActorId, Basis, Candidate, ChangeId, ConflictId, Fact, FactKey, IndividualId, Iri, LinkId,
    Location, ProposalId, RecordId, VersionNo,
};

/// 生の出典。`Store` が記録の登録を確かめてから `Source` にする。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RawSource {
    pub record: RecordId,
    pub location: String,
}

/// 取り込む記録（原文）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRecord {
    pub body: Vec<u8>,
    /// 出所（パス・URL など）。
    pub origin: String,
    pub content_hash: String,
}

/// 登録済みの記録。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: RecordId,
    pub body: Vec<u8>,
    pub origin: String,
    pub content_hash: String,
}

/// 提案の状態。遷移は `Open` から 3 つだけで、遷移先は終わりの状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProposalState {
    Open,
    Confirmed,
    Withdrawn,
    Rejected,
}

/// 取り下げ・却下の主体と理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalDecision {
    pub by: ActorId,
    pub reason: Option<Basis>,
    /// 取り下げ・却下の時刻（UNIX 秒）。
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub id: ProposalId,
    pub proposed_by: ActorId,
    pub candidates: Vec<Candidate>,
    pub state: ProposalState,
    pub decision: Option<ProposalDecision>,
}

/// 確定の履歴 1 件。追記のみ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: ChangeId,
    pub version: VersionNo,
    pub proposal: ProposalId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    /// 確定の時刻（UNIX 秒）。
    pub at: u64,
}

/// `apply` の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedChange {
    pub version: VersionNo,
    pub change: ChangeId,
}

/// 衝突の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictStatus {
    Open,
    Resolved,
}

/// `Backend` が返すエラー。契約（§7.2）が名指す種別だけを持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// `expected` が最新の版と違う（契約 3）。
    Stale {
        expected: VersionNo,
        actual: VersionNo,
    },
    /// 提案が `Open` でない（契約 8）。
    ProposalNotOpen(ProposalId),
    /// 衝突の状態が合わない、または提案が結び付いている（契約 8）。
    ConflictState(ConflictId),
    /// 対象の個体に開いた同一性の衝突がある（契約 9）。
    OpenConflict(IndividualId),
    /// 対象が無い。
    NotFound(String),
    /// 同じ `FactKey` の有効な行がすでにある（契約 7）。
    AlreadyConfirmed,
    /// 保存先の失敗。
    Storage(String),
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale { expected, actual } => {
                write!(f, "版が古い（検査時 {}、現在 {}）", expected.0, actual.0)
            }
            Self::ProposalNotOpen(id) => write!(f, "提案 {} は Open ではありません", id.0),
            Self::ConflictState(id) => write!(f, "衝突 {} の状態が合いません", id.0),
            Self::OpenConflict(id) => write!(
                f,
                "個体 {}/{} に開いた同一性の衝突があります",
                id.namespace().as_str(),
                id.local()
            ),
            Self::NotFound(what) => write!(f, "見つかりません: {what}"),
            Self::AlreadyConfirmed => write!(f, "同じ事実がすでに有効です"),
            Self::Storage(msg) => write!(f, "保存先の失敗: {msg}"),
        }
    }
}

impl std::error::Error for BackendError {}

/// 事実の検索条件。`None` は条件なし。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactQuery {
    pub subject: Option<Iri>,
    pub predicate: Option<Iri>,
}

/// 接続の絞り込み。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkFilter {
    pub individual: Option<IndividualId>,
    /// 取り消し済みも含めるか。
    pub include_revoked: bool,
}

/// 書き出しの形式（出典を落とさないもの）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    NQuads,
    TriG,
    JsonLd,
}

/// 確定層から読んだ接続（生の値）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawIdentityLink {
    pub id: LinkId,
    pub a: IndividualId,
    pub b: IndividualId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub introduced: VersionNo,
    pub revoked: Option<VersionNo>,
}

/// 確定層から読んだ事実（生の値）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawStoredFact {
    pub subject: Iri,
    pub predicate: Iri,
    pub object: RawTerm,
    pub source: RawSource,
    pub introduced: VersionNo,
    pub retracted: Option<VersionNo>,
    pub change: ChangeId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawTerm {
    Iri(Iri),
    Plain(String),
    Lang { value: String, lang: String },
    Typed { value: String, datatype: Iri },
    NoRecord,
}

/// 衝突の種別。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictKind {
    Identity,
    TypeMismatch,
    SourceContradiction,
    Other(String),
}

/// 衝突の対象。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictTarget {
    Individual(IndividualId),
    Fact(Iri),
    Link(LinkId),
    Type(Iri),
}

/// 衝突を出す入口の引数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewConflict {
    pub target: ConflictTarget,
    pub kind: ConflictKind,
    pub candidates: Vec<Candidate>,
    pub basis: Vec<Basis>,
}

/// 誰が何を根拠に解いたか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionRecord {
    pub resolved_by: ActorId,
    /// 提案の確定で閉じたときの提案者（方針の `PolicyId` など）。
    pub proposed_by: Option<ActorId>,
    pub basis: Basis,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub id: ConflictId,
    pub target: ConflictTarget,
    pub kind: ConflictKind,
    pub candidates: Vec<Candidate>,
    pub basis: Vec<Basis>,
    pub status: ConflictStatus,
    pub resolution: Option<ResolutionRecord>,
    pub pending_proposal: Option<ProposalId>,
    pub rejected_proposals: Vec<ProposalId>,
}

/// 型の変更（出典つき。事実の追加と取り消しで表す）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeChange {
    pub add: Vec<Fact>,
    pub retract: Vec<FactKey>,
}

/// `Store` が検査したあとに組む、`apply` に渡す 1 つの原子的な単位。
/// バックエンドは中身を解釈して不変条件を判定しない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    pub proposal: ProposalId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: u64,
    pub add_facts: Vec<Fact>,
    pub retract_facts: Vec<FactKey>,
    pub type_changes: Vec<TypeChange>,
    pub claim_links: Vec<(IndividualId, IndividualId)>,
    pub revoke_links: Vec<LinkId>,
    /// 提案に結び付いた衝突を閉じる指示。
    pub close_conflict: Option<(ConflictId, ResolutionRecord)>,
    /// 開いた同一性の衝突が無いことを前提とする個体。
    pub require_no_open_conflict: Vec<IndividualId>,
}

/// バックエンドの必須の範囲（`docs/library-api.md` §7.2）。契約 1〜9 は適合試験で確かめる。
///
/// ネイティブの `async fn` in trait は `dyn` にできないため、`Store<B: Backend>` で使う（決定の記録 0013）。
pub trait Backend: Send + Sync {
    fn apply(
        &self,
        cs: ChangeSet,
        expected: VersionNo,
    ) -> impl Future<Output = Result<AppliedChange, BackendError>> + Send;

    fn put_record(
        &self,
        rec: NewRecord,
    ) -> impl Future<Output = Result<RecordId, BackendError>> + Send;
    fn record(
        &self,
        id: &RecordId,
    ) -> impl Future<Output = Result<Option<Record>, BackendError>> + Send;

    fn put_proposal(
        &self,
        by: ActorId,
        cands: Vec<Candidate>,
    ) -> impl Future<Output = Result<ProposalId, BackendError>> + Send;
    fn proposal(
        &self,
        id: ProposalId,
    ) -> impl Future<Output = Result<Option<Proposal>, BackendError>> + Send;
    fn proposals(
        &self,
        state: ProposalState,
    ) -> impl Future<Output = Result<Vec<Proposal>, BackendError>> + Send;
    /// Withdrawn / Rejected への遷移だけを受ける。結び付いた衝突があれば同じ単位で外し `rejected_proposals` に追記する。
    fn close_proposal(
        &self,
        id: ProposalId,
        to: ProposalState,
        d: ProposalDecision,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    fn version(&self) -> impl Future<Output = Result<VersionNo, BackendError>> + Send;
    fn facts(
        &self,
        q: &FactQuery,
        at: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<RawStoredFact>, BackendError>> + Send;
    fn facts_by_source(
        &self,
        rec: &RecordId,
        loc: Option<&Location>,
        at: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<RawStoredFact>, BackendError>> + Send;
    fn links(
        &self,
        f: LinkFilter,
        at: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<RawIdentityLink>, BackendError>> + Send;
    fn changes(
        &self,
        since: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<Change>, BackendError>> + Send;

    fn attach_proposal(
        &self,
        id: ConflictId,
        p: ProposalId,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;
    fn put_proposal_attached(
        &self,
        by: ActorId,
        cands: Vec<Candidate>,
        id: ConflictId,
    ) -> impl Future<Output = Result<ProposalId, BackendError>> + Send;
    fn put_conflict(
        &self,
        c: NewConflict,
    ) -> impl Future<Output = Result<ConflictId, BackendError>> + Send;
    fn conflicts(
        &self,
        st: ConflictStatus,
    ) -> impl Future<Output = Result<Vec<Conflict>, BackendError>> + Send;
    fn resolve_conflict(
        &self,
        id: ConflictId,
        r: ResolutionRecord,
        expected: ConflictStatus,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    fn export(
        &self,
        fmt: ExportFormat,
        at: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<u8>, BackendError>> + Send;
}

/// 同じ場所を指す `Location` の生の値から型へ（`Store` が使う）。
impl RawSource {
    /// # Errors
    /// 位置が空なら `ModelError::Empty`。
    pub fn location(&self) -> Result<Location, crate::model::ModelError> {
        Location::new(self.location.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_error_names_both_versions() {
        let e = BackendError::Stale {
            expected: VersionNo(3),
            actual: VersionNo(5),
        };
        let s = e.to_string();
        assert!(s.contains('3') && s.contains('5'));
    }

    #[test]
    fn raw_source_rejects_empty_location() {
        let s = RawSource {
            record: RecordId::new("r1").unwrap_or_else(|_| unreachable!()),
            location: " ".into(),
        };
        assert!(s.location().is_err());
    }

    // ---- trait 越しの実行（ランタイム無し。決定の記録 0013 の見極めの再現） ----

    use std::sync::Mutex;
    use std::task::{Context, Poll, Wake, Waker};

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: std::sync::Arc<Self>) {}
    }

    /// ランタイム無しで future を最後まで進める。
    fn block_on<F: Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let waker = Waker::from(std::sync::Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        loop {
            if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    /// 版と提案の採番だけを持つ試験用の実装。ほかの操作は `Storage` を返す。
    struct Stub {
        version: Mutex<u64>,
    }

    fn unsupported<T>() -> Result<T, BackendError> {
        Err(BackendError::Storage("unsupported".into()))
    }

    impl Backend for Stub {
        async fn apply(
            &self,
            cs: ChangeSet,
            expected: VersionNo,
        ) -> Result<AppliedChange, BackendError> {
            let mut v = self.version.lock().unwrap_or_else(|e| e.into_inner());
            if *v != expected.0 {
                return Err(BackendError::Stale {
                    expected,
                    actual: VersionNo(*v),
                });
            }
            *v += 1;
            let _ = cs;
            Ok(AppliedChange {
                version: VersionNo(*v),
                change: ChangeId(*v),
            })
        }
        async fn put_record(&self, _: NewRecord) -> Result<RecordId, BackendError> {
            unsupported()
        }
        async fn record(&self, _: &RecordId) -> Result<Option<Record>, BackendError> {
            unsupported()
        }
        async fn put_proposal(
            &self,
            _: ActorId,
            _: Vec<Candidate>,
        ) -> Result<ProposalId, BackendError> {
            unsupported()
        }
        async fn proposal(&self, _: ProposalId) -> Result<Option<Proposal>, BackendError> {
            Ok(None)
        }
        async fn proposals(&self, _: ProposalState) -> Result<Vec<Proposal>, BackendError> {
            Ok(vec![])
        }
        async fn close_proposal(
            &self,
            id: ProposalId,
            _: ProposalState,
            _: ProposalDecision,
        ) -> Result<(), BackendError> {
            Err(BackendError::ProposalNotOpen(id))
        }
        async fn version(&self) -> Result<VersionNo, BackendError> {
            Ok(VersionNo(
                *self.version.lock().unwrap_or_else(|e| e.into_inner()),
            ))
        }
        async fn facts(
            &self,
            _: &FactQuery,
            _: Option<VersionNo>,
        ) -> Result<Vec<RawStoredFact>, BackendError> {
            Ok(vec![])
        }
        async fn facts_by_source(
            &self,
            _: &RecordId,
            _: Option<&Location>,
            _: Option<VersionNo>,
        ) -> Result<Vec<RawStoredFact>, BackendError> {
            Ok(vec![])
        }
        async fn links(
            &self,
            _: LinkFilter,
            _: Option<VersionNo>,
        ) -> Result<Vec<RawIdentityLink>, BackendError> {
            Ok(vec![])
        }
        async fn changes(&self, _: Option<VersionNo>) -> Result<Vec<Change>, BackendError> {
            Ok(vec![])
        }
        async fn attach_proposal(&self, _: ConflictId, _: ProposalId) -> Result<(), BackendError> {
            unsupported()
        }
        async fn put_proposal_attached(
            &self,
            _: ActorId,
            _: Vec<Candidate>,
            _: ConflictId,
        ) -> Result<ProposalId, BackendError> {
            unsupported()
        }
        async fn put_conflict(&self, _: NewConflict) -> Result<ConflictId, BackendError> {
            unsupported()
        }
        async fn conflicts(&self, _: ConflictStatus) -> Result<Vec<Conflict>, BackendError> {
            Ok(vec![])
        }
        async fn resolve_conflict(
            &self,
            _: ConflictId,
            _: ResolutionRecord,
            _: ConflictStatus,
        ) -> Result<(), BackendError> {
            unsupported()
        }
        async fn export(
            &self,
            _: ExportFormat,
            _: Option<VersionNo>,
        ) -> Result<Vec<u8>, BackendError> {
            unsupported()
        }
    }

    /// `B: Backend` のジェネリックな関数から、trait 越しに呼べる。
    async fn read_version<B: Backend>(b: &B) -> Result<VersionNo, BackendError> {
        b.version().await
    }

    fn assert_send<T: Send>(_: &T) {}

    #[test]
    fn backend_is_callable_through_generic_without_runtime() {
        let b = Stub {
            version: Mutex::new(7),
        };
        assert_eq!(block_on(read_version(&b)), Ok(VersionNo(7)));
    }

    #[test]
    fn backend_futures_are_send() {
        let b = Stub {
            version: Mutex::new(0),
        };
        assert_send(&b.version());
        assert_send(&read_version(&b));
    }

    #[test]
    fn apply_with_old_version_is_stale_through_trait() {
        let b = Stub {
            version: Mutex::new(5),
        };
        let cs = ChangeSet {
            proposal: ProposalId(1),
            proposed_by: ActorId::new("a").unwrap_or_else(|_| unreachable!()),
            decided_by: ActorId::new("b").unwrap_or_else(|_| unreachable!()),
            at: 0,
            add_facts: vec![],
            retract_facts: vec![],
            type_changes: vec![],
            claim_links: vec![],
            revoke_links: vec![],
            close_conflict: None,
            require_no_open_conflict: vec![],
        };
        let r = block_on(b.apply(cs, VersionNo(4)));
        assert_eq!(
            r,
            Err(BackendError::Stale {
                expected: VersionNo(4),
                actual: VersionNo(5)
            })
        );
    }
}
