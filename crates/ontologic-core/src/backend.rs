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
    Location, ProposalId, RecordId, Source, SplitSpec, TypeSplitSpec, VersionNo,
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

/// 変更の種別（`Change` に残す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Facts,
    TypeChange,
    IdentityClaim,
    IdentityRevoke,
    Split,
    SplitType,
}

/// 確定の履歴 1 件。追記のみ。どの種別の変更でも提案者と承認者を残す（#44）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: ChangeId,
    pub version: VersionNo,
    pub proposal: ProposalId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    /// 確定の時刻（UNIX 秒）。
    pub at: u64,
    pub kinds: Vec<ChangeKind>,
}

/// `apply` の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedChange {
    pub change: Change,
    /// 新しく採番した接続（`ChangeSet.claims` と同じ順）。
    pub links: Vec<LinkId>,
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
    /// `ChangeSet` の前提（`guards`）が破れた。対象に開いた衝突がある（契約 9）。
    OpenConflict(ConflictTarget),
    /// 接続がすでに取り消し済み。
    AlreadyRevoked(LinkId),
    /// 対象が無い。
    NotFound(String),
    /// 同じ `FactKey` の有効な行がすでにある（契約 7）。
    AlreadyConfirmed,
    /// 分解で、元の個体に付く有効な行が振り分けられずに残る（契約 10）。
    SplitIncomplete(Vec<FactKey>),
    /// 分解の部分の個体が、すでに事実か接続を持ったことがある（契約 10。黙った統合の禁止）。
    PartExists(IndividualId),
    TypePartExists(Iri),
    InvalidTypeSplit,
    /// 候補の出典の記録が、このバックエンドに登録されていない（規範の核 第 3 項）。
    UnknownRecord(RecordId),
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
            Self::UnknownRecord(r) => write!(f, "記録 {} は登録されていません", r.as_str()),
            Self::OpenConflict(t) => write!(f, "対象に開いた衝突があります: {t:?}"),
            Self::AlreadyRevoked(id) => write!(f, "接続 {} はすでに取り消し済みです", id.0),
            Self::NotFound(what) => write!(f, "見つかりません: {what}"),
            Self::AlreadyConfirmed => write!(f, "同じ事実がすでに有効です"),
            Self::SplitIncomplete(keys) => {
                write!(
                    f,
                    "分解で振り分けられていない事実が {} 件あります",
                    keys.len()
                )
            }
            Self::TypePartExists(i) => write!(f, "分解の部分の IRI は使用済み: {i:?}"),
            Self::InvalidTypeSplit => write!(
                f,
                "分解対象は有効な事実で確認できるクラスでなければならない"
            ),
            Self::PartExists(i) => write!(
                f,
                "分解の部分 {} はすでに事実か接続を持っています",
                i.iri().as_str()
            ),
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
    /// 単一グラフ。事実は `rdf:Statement`（断定しない）と出典のノードで書く。断定の三つ組は入れない。
    Turtle,
    JsonLd,
}

/// 確定層から読んだ接続（生の値）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawIdentityLink {
    pub id: LinkId,
    pub a: IndividualId,
    pub b: IndividualId,
    pub basis: RawBasis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub introduced: VersionNo,
    pub revoked: Option<VersionNo>,
    pub revoke_basis: Option<RawBasis>,
    /// 取り消しを提案した者（#44）。
    pub revoke_proposed_by: Option<ActorId>,
    pub revoked_by: Option<ActorId>,
}

/// 生の根拠。`Store` が記録の登録を確かめて `Basis` にする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawBasis {
    Source(RawSource),
    Statement(String),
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

/// 「対象に開いた衝突が無いこと」の前提。`kind` を指定したときは、その種別の衝突だけを数える。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictGuard {
    pub target: ConflictTarget,
    pub kind: Option<ConflictKind>,
}

/// 確定する同一性の接続。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLink {
    pub a: IndividualId,
    pub b: IndividualId,
    pub basis: Basis,
}

/// 接続の取り消し。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokeLink {
    pub link: LinkId,
    pub basis: Basis,
}

/// 事実の取り下げ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractFact {
    pub key: FactKey,
    pub basis: Source,
}

/// `Store` が検査したあとに組む、`apply` に渡す 1 つの原子的な単位。
/// バックエンドは中身を解釈して不変条件（出典・分離・人の確認）を判定しない。ただし、検査と書き込みの間に
/// 状況が変わりうる前提（提案が `Open`、`guards`、同じ `FactKey` の二重、取り下げ・取り消しの対象が有効）は
/// `apply` が原子的に確かめる（契約 7〜9）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    /// 確定する提案（`Open → Confirmed` を同じ単位で行う）。
    pub proposal: ProposalId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: u64,
    pub kinds: Vec<ChangeKind>,
    pub add_facts: Vec<Fact>,
    pub retract_facts: Vec<RetractFact>,
    pub claims: Vec<NewLink>,
    pub revokes: Vec<RevokeLink>,
    /// 分解の系譜。事実の取り下げと足し直しは `retract_facts`・`add_facts` に展開済みで、ここは記録と、
    /// 「元の個体に付く有効な行が残らない」「部分が新しい個体」の確かめ（契約 10）に使う。
    pub splits: Vec<SplitSpec>,
    pub type_splits: Vec<TypeSplitSpec>,
    /// 提案に結び付いた衝突を同じ単位で閉じる指示。
    pub resolve_conflicts: Vec<(ConflictId, ResolutionRecord)>,
    /// 前提: これらの対象に開いた衝突が無い（破れていれば `OpenConflict`）。
    pub guards: Vec<ConflictGuard>,
}

/// 確定層から読んだ分解の記録（生の値）。系譜（元 → 部分）は事実ではなく、変更の記録として持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSplitRecord {
    pub id: u64,
    pub version: VersionNo,
    pub change: ChangeId,
    pub individual: IndividualId,
    /// 部分と、そこへ移した（残した）事実の数。
    pub parts: Vec<(IndividualId, usize)>,
    pub basis: RawBasis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: u64,
}

/// 確定層に保存した型の分解の系譜。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTypeSplitRecord {
    pub id: u64,
    pub version: VersionNo,
    pub change: ChangeId,
    pub ty: Iri,
    pub parts: Vec<(Iri, usize)>,
    pub basis: RawBasis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: u64,
}

/// 索引の再構築に使う、記録と出所の対応。
#[derive(Debug)]
pub struct RecordOrigin {
    pub id: RecordId,
    pub origin: String,
    /// この出所の現行版か。取り込み順を記録していない場合は `None`。
    pub is_current: Option<bool>,
}

/// バックエンドの必須の範囲（`docs/library-api.md` §7.2）。契約 1〜10 は適合試験で確かめる。
///
/// ネイティブの `async fn` in trait は `dyn` にできないため、`Store<B: Backend>` で使う（決定の記録 0013）。
pub trait Backend: Send + Sync {
    fn apply(
        &self,
        cs: ChangeSet,
        expected: VersionNo,
    ) -> impl Future<Output = Result<AppliedChange, BackendError>> + Send;

    /// 原文を登録し、同じ内容の再登録でも出所との対応を保存する。
    fn put_record(
        &self,
        rec: NewRecord,
    ) -> impl Future<Output = Result<RecordId, BackendError>> + Send;
    fn record(
        &self,
        id: &RecordId,
    ) -> impl Future<Output = Result<Option<Record>, BackendError>> + Send;

    /// 記録が登録済みかだけを返す。本文を読まない（`Store::source` が事実ごとに呼ぶので、
    /// 本文が大きい記録で 2 乗にならないようにする。#194）。既定は `record` で読んで調べる。
    fn record_exists(
        &self,
        id: &RecordId,
    ) -> impl Future<Output = Result<bool, BackendError>> + Send {
        async move { Ok(self.record(id).await?.is_some()) }
    }

    /// 索引の再構築に使う記録 ID と全出所の対応。各組は一度だけ返す。
    /// 対応していないバックエンドではエラーを返す。
    fn record_origins(
        &self,
    ) -> impl Future<Output = Result<Vec<(RecordId, String)>, BackendError>> + Send {
        std::future::ready(Err(BackendError::Storage(
            "このバックエンドは記録の出所の列挙に対応していません".into(),
        )))
    }

    /// 出所と版の状態を同じ時点のデータから取得する。
    fn record_versions(
        &self,
    ) -> impl Future<Output = Result<Vec<RecordOrigin>, BackendError>> + Send {
        async {
            Ok(self
                .record_origins()
                .await?
                .into_iter()
                .map(|(id, origin)| RecordOrigin {
                    id,
                    origin,
                    is_current: None,
                })
                .collect())
        }
    }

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
    /// 分解の記録。`since` より後の版のものを版の順に返す。
    fn splits(
        &self,
        since: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<RawSplitRecord>, BackendError>> + Send;
    /// 型の分解の記録。`since` より後の版を返す。
    fn type_splits(
        &self,
        since: Option<VersionNo>,
    ) -> impl Future<Output = Result<Vec<RawTypeSplitRecord>, BackendError>> + Send;
    /// この個体が、取り下げ済みを含めて事実の主語・目的語、または接続の端になったことがあるか（`PartExists` の確かめ）。
    fn individual_seen(
        &self,
        id: &IndividualId,
    ) -> impl Future<Output = Result<bool, BackendError>> + Send;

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

    /// 取り下げ済みの行と取り消した接続を含む書き出し。どの行も断定しない。
    fn export_history(
        &self,
        fmt: ExportFormat,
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
    use std::task::{Context, Poll, Waker};

    /// ランタイム無しで future を最後まで進める。即座に終わる future 専用（`Pending` を返す future を渡すと止まらない）。
    fn block_on<F: Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = Context::from_waker(Waker::noop());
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
            Ok(AppliedChange {
                change: Change {
                    id: ChangeId(*v),
                    version: VersionNo(*v),
                    proposal: cs.proposal,
                    proposed_by: cs.proposed_by,
                    decided_by: cs.decided_by,
                    at: cs.at,
                    kinds: cs.kinds,
                },
                links: vec![],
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
        async fn type_splits(
            &self,
            _: Option<VersionNo>,
        ) -> Result<Vec<RawTypeSplitRecord>, BackendError> {
            Ok(Vec::new())
        }

        async fn splits(&self, _: Option<VersionNo>) -> Result<Vec<RawSplitRecord>, BackendError> {
            Ok(vec![])
        }
        async fn individual_seen(&self, _: &IndividualId) -> Result<bool, BackendError> {
            Ok(false)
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
        async fn export_history(&self, _: ExportFormat) -> Result<Vec<u8>, BackendError> {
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
            kinds: vec![],
            add_facts: vec![],
            retract_facts: vec![],
            claims: vec![],
            revokes: vec![],
            splits: vec![],
            type_splits: vec![],
            resolve_conflicts: vec![],
            guards: vec![],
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
