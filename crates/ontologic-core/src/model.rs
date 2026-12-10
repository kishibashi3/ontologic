//! 読み取りの型・バックエンドとやり取りする値（`docs/library-api.md` §3.3・§5・§6・§8）。

use crate::types::{
    ActorId, Basis, Candidate, ChangeId, ConflictId, Fact, FactKey, IndividualId, Iri, LinkId,
    ProposalId, RawSource, RecordId, Term, TypeId, VersionNo,
};

/// Unix 秒。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(pub i64);

/// バックエンドが返す生の出典つき事実。`Store` が記録の登録を確かめて `StoredFact` にする。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawStoredFact {
    pub subject: Iri,
    pub predicate: Iri,
    pub object: Term,
    pub source: RawSource,
    pub introduced: VersionNo,
    pub retracted: Option<VersionNo>,
    pub change: ChangeId,
}

/// 確定層から読んだ事実。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFact {
    pub key: FactKey,
    pub fact: Fact,
    /// この版から有効
    pub introduced: VersionNo,
    /// この版で取り下げ（以降は無効）
    pub retracted: Option<VersionNo>,
    pub change: ChangeId,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactQuery {
    pub subject: Option<Iri>,
    pub predicate: Option<Iri>,
    pub object: Option<Term>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Facts,
    TypeChange,
    IdentityClaim,
    IdentityRevoke,
}

/// 確定の履歴 1 件。追記のみ。提案者と承認者をどの種別の変更でも残す（#44）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub id: ChangeId,
    pub version: VersionNo,
    pub proposal: ProposalId,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: Timestamp,
    pub kinds: Vec<ChangeKind>,
}

/// バックエンドが返す生の根拠。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawBasis {
    Source(RawSource),
    Statement(String),
}

/// バックエンドが返す生の接続。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawLink {
    pub id: LinkId,
    pub a: IndividualId,
    pub b: IndividualId,
    pub basis: RawBasis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub introduced: VersionNo,
    pub revoked: Option<VersionNo>,
    pub revoke_basis: Option<RawBasis>,
    pub revoke_proposed_by: Option<ActorId>,
    pub revoked_by: Option<ActorId>,
}

/// 根拠つきの接続。個体は統合されず、この行が同一性の主張の記録になる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityLink {
    pub id: LinkId,
    pub a: IndividualId,
    pub b: IndividualId,
    pub basis: Basis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub introduced: VersionNo,
    pub revoked: Option<VersionNo>,
    pub revoke_basis: Option<Basis>,
    /// 取り消しを提案した者（#44。取り消しにも提案者と承認者の分離を後から確かめられる）
    pub revoke_proposed_by: Option<ActorId>,
    pub revoked_by: Option<ActorId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkFilter {
    /// 指定した版で有効な接続だけ
    #[default]
    Active,
    /// 取り消し済みを含む全部
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProposalState {
    Open,
    Confirmed,
    Withdrawn,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposalDecision {
    pub by: ActorId,
    pub reason: Option<String>,
    pub at: Timestamp,
}

/// バックエンドが保存する提案。中身は `Store` が符号化した不透明な文字列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawProposal {
    pub id: ProposalId,
    pub proposed_by: ActorId,
    pub payload: String,
    pub state: ProposalState,
    pub decision: Option<ProposalDecision>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub id: ProposalId,
    pub proposed_by: ActorId,
    pub candidates: Vec<Candidate>,
    pub state: ProposalState,
    pub decision: Option<ProposalDecision>,
}

/// 衝突の対象（個体・事実・接続・型。設計書 §2.6、#42）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictTarget {
    Individual(IndividualId),
    /// `FactKey::canonical()` の値
    Fact(String),
    Link(LinkId),
    Type(TypeId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    Identity,
    TypeMismatch,
    SourceContradiction,
    Other(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConflictStatus {
    Open,
    Resolved,
}

/// 誰が何を根拠に解いたか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolutionRecord {
    /// 解いた主体（承認者の `ActorId`、または方針の `policy:<id>`）
    pub by: String,
    /// 解決のために提案を出した主体（方針が `Propose` で解いたときの方針）
    pub proposed_by: Option<String>,
    pub basis: String,
    pub at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    pub basis: Basis,
}

pub struct NewConflict {
    pub target: ConflictTarget,
    pub kind: ConflictKind,
    pub candidates: Vec<Candidate>,
    pub basis: Vec<Basis>,
}

/// バックエンドに渡す衝突。候補と根拠は不透明な文字列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawNewConflict {
    pub target: ConflictTarget,
    pub kind: ConflictKind,
    pub payload: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawConflict {
    pub id: ConflictId,
    pub target: ConflictTarget,
    pub kind: ConflictKind,
    pub payload: String,
    pub status: ConflictStatus,
    pub resolution: Option<ResolutionRecord>,
    pub pending_proposal: Option<ProposalId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub id: ConflictId,
    pub target: ConflictTarget,
    pub kind: ConflictKind,
    pub candidates: Vec<Candidate>,
    pub basis: Vec<Basis>,
    pub status: ConflictStatus,
    pub resolution: Option<ResolutionRecord>,
    pub pending_proposal: Option<ProposalId>,
}

/// 記録（取り込んだ原文）の登録。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRecord {
    pub id: RecordId,
    /// 原文のバイト列
    pub content: Vec<u8>,
    /// 出所（パスなど）
    pub origin: String,
    pub registered_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: RecordId,
    pub content: Vec<u8>,
    pub origin: String,
    pub registered_at: Timestamp,
}

/// 名寄せの読み取り結果。連結成分ごとに 1 つの代表を持つ。個体は統合されない。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentityView {
    representative: std::collections::BTreeMap<IndividualId, IndividualId>,
    links: Vec<LinkId>,
}

impl IdentityView {
    pub(crate) fn new(
        representative: std::collections::BTreeMap<IndividualId, IndividualId>,
        links: Vec<LinkId>,
    ) -> Self {
        IdentityView {
            representative,
            links,
        }
    }

    /// 代表を返す。接続に現れない個体は自分自身。
    #[must_use]
    pub fn representative(&self, id: &IndividualId) -> IndividualId {
        self.representative
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.clone())
    }

    /// 同じ代表に寄る（根拠つきの接続でつながっている）か。
    #[must_use]
    pub fn same(&self, a: &IndividualId, b: &IndividualId) -> bool {
        self.representative(a) == self.representative(b)
    }

    /// つないだ根拠となった接続。
    #[must_use]
    pub fn links(&self) -> &[LinkId] {
        &self.links
    }
}
