//! `Store` が返す読み取りの型（`docs/library-api.md` §3.3・§5・§8）。
//!
//! バックエンドが返す生の値（`Raw*`、`backend.rs`）に、`Store` が記録の登録を確かめて `Source` を付けた形。

use std::collections::BTreeMap;

use crate::model::{
    ActorId, Basis, ChangeId, Fact, FactKey, IndividualId, LinkId, VersionNo,
};

/// 確定層から読んだ事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFact {
    pub key: FactKey,
    pub fact: Fact,
    /// この版から有効。
    pub introduced: VersionNo,
    /// この版で取り下げ（以降は無効）。
    pub retracted: Option<VersionNo>,
    pub change: ChangeId,
}

/// 根拠つきの接続。個体は統合されず、この行が同一性の主張の記録になる。
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// 取り消しを提案した者（#44。取り消しにも、提案者と承認者の分離を後から確かめられる）。
    pub revoke_proposed_by: Option<ActorId>,
    pub revoked_by: Option<ActorId>,
}

/// 衝突を解く人の判断。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub basis: Basis,
}

/// 名寄せの読み取り結果。連結成分ごとに 1 つの代表を持つ。個体は統合されない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityView {
    representative: BTreeMap<IndividualId, IndividualId>,
    links: Vec<LinkId>,
}

impl IdentityView {
    pub(crate) fn new(
        representative: BTreeMap<IndividualId, IndividualId>,
        links: Vec<LinkId>,
    ) -> Self {
        Self {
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
