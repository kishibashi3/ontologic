//! エラー。種別のあるエラーで返し、文字列に頼らない。

use std::fmt;

use crate::types::{ConflictId, ProposalId, RecordId};

/// `Store` の公開 API のエラー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 出典が指す記録が未登録
    UnknownRecord(RecordId),
    /// 承認者が人でない
    NotHuman,
    /// 提案者と承認者が同じ（規範の核 第 2 項）
    SelfApproval,
    /// 提案者でない者が取り下げようとした
    NotProposer,
    /// 根拠が空
    EmptyBasis,
    /// 空の提案
    EmptyProposal,
    /// 入力が不正（型・個体の定義など）
    InvalidInput(String),
    /// 同じ個体どうしの接続
    SelfLink,
    /// 対象（提案・事実・接続・衝突・記録）が無い
    NotFound(String),
    /// 同じ事実が有効なまま確定済み
    AlreadyConfirmed,
    /// 接続がすでに取り消し済み
    AlreadyRevoked,
    /// 提案が `Open` でない
    ProposalNotOpen(ProposalId),
    /// 対象に開いた衝突が残っている（#42）
    OpenConflict,
    /// 衝突の状態が合わない
    ConflictState(ConflictId),
    /// 方針が不変の決めごとに反した。衝突はキューに残る
    PolicyViolation(ConflictId),
    /// 確定の検査と書き込みの間に別の確定が続けて入り、再試行を尽くした
    Stale,
    /// バックエンドの失敗
    Backend(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

/// バックエンドが返すエラー。`Store` が `Error` に写す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// `expected` が最新の版と違う
    Stale,
    ProposalNotOpen(ProposalId),
    /// `ChangeSet` の前提（開いた衝突が無いこと）が破れた
    OpenConflict,
    NotFound(String),
    AlreadyConfirmed,
    AlreadyRevoked,
    ConflictState(ConflictId),
    /// 保存先の失敗・壊れた記録
    Storage(String),
}

impl From<BackendError> for Error {
    fn from(e: BackendError) -> Self {
        match e {
            BackendError::Stale => Error::Stale,
            BackendError::ProposalNotOpen(p) => Error::ProposalNotOpen(p),
            BackendError::OpenConflict => Error::OpenConflict,
            BackendError::NotFound(s) => Error::NotFound(s),
            BackendError::AlreadyConfirmed => Error::AlreadyConfirmed,
            BackendError::AlreadyRevoked => Error::AlreadyRevoked,
            BackendError::ConflictState(c) => Error::ConflictState(c),
            BackendError::Storage(s) => Error::Backend(s),
        }
    }
}
