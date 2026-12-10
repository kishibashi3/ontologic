//! バックエンドの境界（`docs/library-api.md` §7）。
//!
//! trait は小さく、検査済みの値だけを受ける。不変条件（出典・分離・人の確認・衝突）の検査は
//! `Store` の仕事で、バックエンドは「検査済みの変更を原子的に保存する」と「版つきで読む」だけを持つ。
//!
//! 読み取りの戻り値は、`Source` を作れないバックエンドのために生の値（`Raw*`）にする（§3.2）。

use std::fmt;

use crate::model::{
    ActorId, Basis, Candidate, ChangeId, ConflictId, IndividualId, Iri, LinkId, Location,
    ProposalId, RecordId, VersionNo,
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
}
