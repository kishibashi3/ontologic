//! `Store` が返す読み取りの型（`docs/library-api.md` §3.3・§5・§8）。
//!
//! バックエンドが返す生の値（`Raw*`、`backend.rs`）に、`Store` が記録の登録を確かめて `Source` を付けた形。

use std::collections::BTreeMap;

use crate::model::{
    ActorId, Basis, ChangeId, Fact, FactKey, IndividualId, LinkId, Location, RecordId, SplitPart,
    VersionNo,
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

/// 分解の記録。誰が・いつ・何を何に割ったか。系譜（元 → 部分）は事実にせず、変更の記録として持つ
/// （出典のない事実を作らない。規範の核 第 3 項）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitRecord {
    pub version: VersionNo,
    pub change: ChangeId,
    pub individual: IndividualId,
    /// 部分と、そこへ移した（元の個体を残す部分では、残した）事実の数。
    pub parts: Vec<(IndividualId, usize)>,
    pub basis: Basis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: u64,
}

/// 振り分けの規則が当てる出典。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSelector {
    /// 記録全体。
    Record(RecordId),
    /// 記録の、ある位置。
    Location(RecordId, Location),
}

/// 「この出典の事実は、この部分に入れる」という規則。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitRule {
    pub part: IndividualId,
    pub source: SourceSelector,
}

/// 出典で振り分けた下書き。読むだけで版を進めない。人が `unassigned`・`ambiguous` を解いてから
/// `SplitSpec` を作る。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitPlan {
    /// 規則の部分ごとの振り分け（規則に現れた順）。
    pub spec_parts: Vec<SplitPart>,
    /// どの規則にも当たらなかった行。
    pub unassigned: Vec<FactKey>,
    /// 2 つ以上の部分の規則に当たった行と、その部分。優先順位で黙って選ばない。
    pub ambiguous: Vec<(FactKey, Vec<IndividualId>)>,
}

/// 型の分解の系譜。部分ごとの件数には、元の IRI に残した行も含む。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSplitRecord {
    pub version: VersionNo,
    pub change: ChangeId,
    pub ty: crate::model::Iri,
    pub parts: Vec<(crate::model::Iri, usize)>,
    pub basis: Basis,
    pub proposed_by: ActorId,
    pub decided_by: ActorId,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSplitRule {
    pub part: crate::model::Iri,
    pub source: SourceSelector,
}

/// 移動先が一つに決まった行のうち、元の IRI に残さない行の件数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeRowCounts {
    pub definitions: usize,
    pub typings: usize,
    pub subclasses: usize,
    pub domains: usize,
    pub ranges: usize,
    pub other: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSplitPlan {
    pub spec_parts: Vec<crate::model::TypeSplitPart>,
    pub unassigned: Vec<FactKey>,
    pub ambiguous: Vec<(FactKey, Vec<crate::model::Iri>)>,
    pub moved: TypeRowCounts,
}
