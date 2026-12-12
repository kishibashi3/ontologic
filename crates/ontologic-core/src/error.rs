//! `Store` の公開 API のエラー。種別のあるエラーで返し、文字列に頼らない。
//!
//! バックエンドのエラー（`BackendError`）は `backend.rs` にあり、`Store` が `Error` に写す。

use std::fmt;

use crate::backend::BackendError;
use crate::model::{ConflictId, FactKey, IndividualId, LinkId, ModelError, ProposalId, RecordId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 出典が指す記録が未登録。
    UnknownRecord(RecordId),
    /// 承認者が人でない。
    NotHuman,
    /// 提案者と承認者が同じ（規範の核 第 2 項）。
    SelfApproval,
    /// 提案者でない者が取り下げようとした。
    NotProposer,
    /// 根拠が空。
    EmptyBasis,
    /// 空の提案。
    EmptyProposal,
    /// 入力が不正（型・個体の定義など）。
    InvalidInput(String),
    /// 同じ個体どうしの接続。
    SelfLink,
    /// 対象（提案・事実・接続・衝突・記録）が無い。
    NotFound(String),
    /// 同じ事実が有効なまま確定済み。
    AlreadyConfirmed,
    /// 接続がすでに取り消し済み。
    AlreadyRevoked,
    /// 分解で、元の個体に付く有効な行が振り分けられずに残る。
    SplitIncomplete(Vec<FactKey>),
    /// 分解の部分の個体が、すでに事実か接続を持ったことがある。
    PartExists(IndividualId),
    TypePartExists(crate::model::Iri),
    SplitType {
        ty: crate::model::Iri,
        parts: Vec<crate::model::Iri>,
    },
    /// 分解する個体に有効な接続が付いている（同じ提案で取り消していない）。
    SplitHasLinks(Vec<LinkId>),
    /// 同じ提案で取り消した接続（`link`）と同じ根拠で、その相手と部分（元の個体を残すときはそれ）を
    /// つなぐ `ClaimIdentity` は付けられない。付け直しには新しい根拠が要る。
    SplitReusedBasis {
        link: LinkId,
        part: IndividualId,
    },
    /// 分解された個体に、新しい事実・接続は付けられない。`parts` は分解の部分。宛先を直す。
    SplitIndividual {
        individual: IndividualId,
        parts: Vec<IndividualId>,
    },
    /// 提案が `Open` でない。
    ProposalNotOpen(ProposalId),
    /// 対象に開いた衝突が残っている（#42）。
    OpenConflict,
    /// 衝突の状態が合わない。
    ConflictState(ConflictId),
    /// 方針が不変の決めごとに反した。衝突はキューに残る。
    PolicyViolation(ConflictId),
    /// 確定の検査と書き込みの間に別の確定が続けて入り、再試行を尽くした。
    Stale,
    /// バックエンドの失敗。
    Backend(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

impl From<ModelError> for Error {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::NotHuman => Error::NotHuman,
            ModelError::EmptyBasis => Error::EmptyBasis,
            ModelError::Empty { .. } => Error::InvalidInput(e.to_string()),
        }
    }
}

impl From<BackendError> for Error {
    fn from(e: BackendError) -> Self {
        match e {
            BackendError::Stale { .. } => Error::Stale,
            BackendError::ProposalNotOpen(p) => Error::ProposalNotOpen(p),
            BackendError::ConflictState(c) => Error::ConflictState(c),
            BackendError::OpenConflict(_) => Error::OpenConflict,
            BackendError::AlreadyRevoked(_) => Error::AlreadyRevoked,
            BackendError::NotFound(s) => Error::NotFound(s),
            BackendError::AlreadyConfirmed => Error::AlreadyConfirmed,
            BackendError::SplitIncomplete(k) => Error::SplitIncomplete(k),
            BackendError::PartExists(i) => Error::PartExists(i),
            BackendError::TypePartExists(i) => Error::TypePartExists(i),
            BackendError::InvalidTypeSplit => Error::InvalidInput(e.to_string()),
            BackendError::UnknownRecord(r) => Error::UnknownRecord(r),
            BackendError::Storage(s) => Error::Backend(s),
        }
    }
}
