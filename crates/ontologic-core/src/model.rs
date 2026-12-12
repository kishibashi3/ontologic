//! 語彙ストアの基本の型（`docs/library-api.md` §3・§4.1）。
//!
//! 出典のない事実を型で作れないこと（根の `CLAUDE.md`「規範の核」第 3 項）と、
//! 名前空間のない個体を作れないこと（同第 4 項）を、この層で強制する。

use std::fmt;

/// 型の構築が拒まれた理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// 空の文字列を受け取った。`field` は対象の名前。
    Empty { field: &'static str },
    /// 人でない主体から `Approver` を作ろうとした。
    NotHuman,
    /// 空（空白だけを含む）の根拠の説明。
    EmptyBasis,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty { field } => write!(f, "{field} が空です"),
            Self::NotHuman => write!(f, "承認者は人の主体でなければなりません"),
            Self::EmptyBasis => write!(f, "根拠の説明が空です"),
        }
    }
}

impl std::error::Error for ModelError {}

fn non_empty(field: &'static str, s: impl Into<String>) -> Result<String, ModelError> {
    let s = s.into();
    if s.trim().is_empty() {
        Err(ModelError::Empty { field })
    } else {
        Ok(s)
    }
}

macro_rules! string_id {
    ($(#[$m:meta])* $name:ident, $field:literal) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// 空でない文字列から作る。
            ///
            /// # Errors
            /// 空（空白だけ）の文字列は `ModelError::Empty`。
            pub fn new(s: impl Into<String>) -> Result<Self, ModelError> {
                non_empty($field, s).map(Self)
            }

            /// 文字列として見る。
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

macro_rules! num_id {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u64);
    };
}

string_id!(
    /// 記録（取り込んだ原文）の識別子。
    RecordId,
    "RecordId"
);
string_id!(
    /// 個体の名前空間。
    Namespace,
    "Namespace"
);
string_id!(
    /// 型の識別子。
    TypeId,
    "TypeId"
);

impl TypeId {
    /// 型の定義を表す事実の主語になる IRI。
    ///
    /// # Panics
    /// 起きない（`TypeId` は空でないので、接頭辞をつけた IRI も空でない）。
    #[must_use]
    pub fn iri(&self) -> Iri {
        Iri(format!("urn:ontologic:type:{}", self.0))
    }
}
string_id!(
    /// 述語・型・個体の項。内部表現は RDF の IRI と互換。
    Iri,
    "Iri"
);
string_id!(
    /// 主体の識別子。
    ActorId,
    "ActorId"
);
string_id!(
    /// 記録の中の位置（"p.3"、"L10-L14" など）。
    Location,
    "Location"
);

num_id!(
    /// 確定のたびに 1 進む版。
    VersionNo
);
num_id!(
    /// 提案の識別子（バックエンドが採番し、永続する）。
    ProposalId
);
num_id!(
    /// 変更の識別子。
    ChangeId
);
num_id!(
    /// 接続の識別子。
    LinkId
);
num_id!(
    /// 衝突の識別子。
    ConflictId
);

/// 名前空間つきの個体の識別子。同名でも名前空間が違えば別の個体。
///
/// 名前空間なしで作る構築関数は置かない。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IndividualId {
    ns: Namespace,
    local: String,
}

impl IndividualId {
    /// 名前空間と名前から作る。
    ///
    /// # Errors
    /// 名前が空（空白だけ）なら `ModelError::Empty`。
    pub fn new(ns: Namespace, local: impl Into<String>) -> Result<Self, ModelError> {
        Ok(Self {
            ns,
            local: non_empty("IndividualId.local", local)?,
        })
    }

    #[must_use]
    pub fn namespace(&self) -> &Namespace {
        &self.ns
    }

    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    /// 事実の主語に使う IRI。名前空間と名前を別々にパーセント符号化して並べるので、
    /// 名前空間が違えば（同名でも）違う IRI になる。
    #[must_use]
    pub fn iri(&self) -> Iri {
        Iri(format!(
            "urn:ontologic:ind:{}:{}",
            pct(self.ns.as_str()),
            pct(&self.local)
        ))
    }
}

impl IndividualId {
    /// `iri()` の逆。`iri()` が作る形の IRI だけを個体とみなし、それ以外（語彙の項目など個体でない主語、
    /// 正規形でない符号化）は `None`。
    #[must_use]
    pub fn from_iri(iri: &Iri) -> Option<Self> {
        let rest = iri.as_str().strip_prefix("urn:ontologic:ind:")?;
        let (ns, local) = rest.split_once(':')?;
        let id = Self::new(Namespace::new(unpct(ns)?).ok()?, unpct(local)?).ok()?;
        // 正規形でない符号化（余分な `%41`、小文字の 16 進など）は個体の IRI ではない
        (id.iri() == *iri).then_some(id)
    }
}

/// `pct` の逆。不正な符号化なら `None`。
fn unpct(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// 英数字と `-._~` 以外をパーセント符号化する（`:` も符号化するので、区切りに使える）。
pub(crate) fn pct(s: &str) -> String {
    use std::fmt::Write as _;
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(char::from(b));
        } else {
            let _ = write!(o, "%{b:02X}");
        }
        o
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    Human,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub id: ActorId,
    pub kind: ActorKind,
}

impl Actor {
    /// 人の主体。
    ///
    /// # Errors
    /// 識別子が空（空白だけ）なら `ModelError::Empty`。
    pub fn human(id: impl Into<String>) -> Result<Self, ModelError> {
        Ok(Self {
            id: ActorId::new(id)?,
            kind: ActorKind::Human,
        })
    }

    /// エージェントの主体。
    ///
    /// # Errors
    /// 識別子が空（空白だけ）なら `ModelError::Empty`。
    pub fn agent(id: impl Into<String>) -> Result<Self, ModelError> {
        Ok(Self {
            id: ActorId::new(id)?,
            kind: ActorKind::Agent,
        })
    }
}

/// 人の確認を経た承認者。`confirm` はこの型だけを受ける（§4.3 の 1）。
///
/// 人であることは呼び出す側の申告で、ライブラリは確かめられない（§4.3 の限界）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approver(Actor);

impl Approver {
    /// 承認者の主体の識別子。
    #[must_use]
    pub fn id(&self) -> &ActorId {
        &self.0.id
    }

    /// # Errors
    /// `kind` が `Human` でなければ `ModelError::NotHuman`。
    pub fn human(actor: Actor) -> Result<Self, ModelError> {
        if actor.kind == ActorKind::Human {
            Ok(Self(actor))
        } else {
            Err(ModelError::NotHuman)
        }
    }

    #[must_use]
    pub fn actor(&self) -> &Actor {
        &self.0
    }
}

/// 登録済みの記録の、ある位置を指す出典。
///
/// 構築は `Store::source`（記録の登録を確かめる）だけが行う。クレートの外からは作れない。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    record: RecordId,
    location: Location,
}

impl Source {
    /// 記録の登録を確かめた側（`Store`）だけが呼ぶ。
    pub(crate) fn issue(record: RecordId, location: Location) -> Self {
        Self { record, location }
    }

    #[must_use]
    pub fn record(&self) -> &RecordId {
        &self.record
    }

    #[must_use]
    pub fn location(&self) -> &Location {
        &self.location
    }
}

/// 文字列・言語タグつき・型つきのリテラル。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Literal {
    Plain(String),
    Lang { value: String, lang: String },
    Typed { value: String, datatype: Iri },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Term {
    Iri(Iri),
    Literal(Literal),
    /// 「記録なし」。欠落を確かめたという値で、出典の欠落ではない（§3.2）。
    NoRecord,
}

/// 出典つきの事実。出典なしでは作れない。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fact {
    subject: Iri,
    predicate: Iri,
    object: Term,
    source: Source,
}

impl Fact {
    #[must_use]
    pub fn new(subject: Iri, predicate: Iri, object: Term, source: Source) -> Self {
        Self {
            subject,
            predicate,
            object,
            source,
        }
    }

    #[must_use]
    pub fn subject(&self) -> &Iri {
        &self.subject
    }

    #[must_use]
    pub fn predicate(&self) -> &Iri {
        &self.predicate
    }

    #[must_use]
    pub fn object(&self) -> &Term {
        &self.object
    }

    #[must_use]
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// 出典まで含む同一性。同じ三つ組でも出典が違えば別の鍵。
    #[must_use]
    pub fn key(&self) -> FactKey {
        FactKey(self.clone())
    }
}

/// `(主語, 述語, 目的語, 出典)` で決まる事実の同一性。取り消し・分解が指す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FactKey(Fact);

impl FactKey {
    #[must_use]
    pub fn fact(&self) -> &Fact {
        &self.0
    }
}

/// 根拠。出典、または説明。
///
/// `Statement` の variant は直接作れるので、空の説明も作れる。空は `confirm` の検査 3 で `EmptyBasis` として拒む。
/// `Basis::statement` は空を拒む便宜の構築関数で、検査の代わりではない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Basis {
    Source(Source),
    Statement(String),
}

impl Basis {
    /// 説明の根拠を作る。
    ///
    /// # Errors
    /// 空（空白だけ）なら `ModelError::EmptyBasis`。
    pub fn statement(s: impl Into<String>) -> Result<Self, ModelError> {
        let s = s.into();
        if s.trim().is_empty() {
            Err(ModelError::EmptyBasis)
        } else {
            Ok(Self::Statement(s))
        }
    }
}

/// 型の変更。`add` の事実の主語は `type_id.iri()` でなければならない（`Store::propose` が検査する）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeChange {
    pub type_id: TypeId,
    pub add: Vec<Fact>,
    pub retract: Vec<FactKey>,
    /// 取り消しの根拠。
    pub basis: Source,
}

/// 割ったあとの個体 1 つと、そこへ振り分ける事実（出典に戻って決めた振り分け）。
///
/// `facts` は元の個体が主語または目的語の位置にある有効な行の `FactKey`。元の個体を部分として残すとき
/// （`id` が元の個体と同じ）の `facts` は、元の個体に残す行である（取り下げない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitPart {
    pub id: IndividualId,
    pub facts: Vec<FactKey>,
}

/// 個体の分解（`docs/library-api.md` §4.4）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitSpec {
    /// 割る対象。
    pub individual: IndividualId,
    /// 割ったあとの個体。2 つ以上。どの `FactKey` も 1 つの部分にだけ入る。
    pub parts: Vec<SplitPart>,
    /// なぜ割るか。空は `EmptyBasis`。
    pub basis: Basis,
}

/// 型の分解の部分と、そこへ割り当てる有効な事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSplitPart {
    pub id: Iri,
    pub facts: Vec<FactKey>,
}

/// 出典ごとの振り分けで型を分解する提案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSplitSpec {
    pub ty: Iri,
    pub parts: Vec<TypeSplitPart>,
    pub basis: Basis,
}

/// 提案の中の 1 件の変更。確定層に入る変更はすべてこれを通る（§4.1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Candidate {
    AddFact(Fact),
    Retract {
        key: FactKey,
        basis: Source,
    },
    /// 型の追加・変更。型の定義は事実で、追加と取り消しで表す。
    ChangeType(TypeChange),
    ClaimIdentity {
        a: IndividualId,
        b: IndividualId,
        basis: Basis,
    },
    RevokeIdentity {
        link: LinkId,
        basis: Basis,
    },
    /// 個体の分解。事実は取り下げて振り分け先に足す。過去の版は書き換えない（#21）。
    Split(SplitSpec),
    SplitType(TypeSplitSpec),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn individual_iri_round_trips() -> Result<(), ModelError> {
        for (ns, local) in [("A部", "田中"), ("a:b", "x/y%z"), ("n", "a b")] {
            let id = IndividualId::new(Namespace::new(ns)?, local)?;
            assert_eq!(IndividualId::from_iri(&id.iri()), Some(id));
        }
        assert_eq!(IndividualId::from_iri(&Iri::new("urn:x:a")?), None);
        // 往復で一致しない（正規形でない）IRI は個体にしない
        for bad in [
            "urn:ontologic:ind:%41:u1",
            "urn:ontologic:ind:A:%c3%a9",
            "urn:ontologic:ind:A:%+F",
            "urn:ontologic:ind:A:x:y",
            "urn:ontologic:ind:A:田中",
        ] {
            assert_eq!(IndividualId::from_iri(&Iri::new(bad)?), None, "{bad}");
        }
        assert_eq!(
            IndividualId::from_iri(&Iri::new("urn:ontologic:ind:a:%ZZ")?),
            None
        );
        Ok(())
    }

    fn src(rec: &str, loc: &str) -> Result<Source, ModelError> {
        Ok(Source::issue(RecordId::new(rec)?, Location::new(loc)?))
    }

    #[test]
    fn same_name_in_different_namespaces_is_different() -> Result<(), ModelError> {
        let a = IndividualId::new(Namespace::new("A部")?, "田中")?;
        let b = IndividualId::new(Namespace::new("B部")?, "田中")?;
        assert_ne!(a, b);
        Ok(())
    }

    #[test]
    fn empty_names_are_rejected() {
        assert_eq!(Iri::new("  "), Err(ModelError::Empty { field: "Iri" }));
        assert!(Namespace::new("").is_err());
    }

    #[test]
    fn approver_requires_human() -> Result<(), ModelError> {
        let agent = Actor {
            id: ActorId::new("ai")?,
            kind: ActorKind::Agent,
        };
        assert_eq!(Approver::human(agent), Err(ModelError::NotHuman));
        let human = Actor {
            id: ActorId::new("kishi")?,
            kind: ActorKind::Human,
        };
        assert!(Approver::human(human).is_ok());
        Ok(())
    }

    #[test]
    fn fact_key_distinguishes_sources() -> Result<(), ModelError> {
        let mk = |s| -> Result<Fact, ModelError> {
            Ok(Fact::new(
                Iri::new("ex:a")?,
                Iri::new("ex:p")?,
                Term::Literal(Literal::Plain("v".into())),
                s,
            ))
        };
        let f1 = mk(src("r1", "p.1")?)?;
        let f2 = mk(src("r2", "p.1")?)?;
        assert_ne!(f1.key(), f2.key());
        assert_eq!(f1.key(), mk(src("r1", "p.1")?)?.key());
        Ok(())
    }

    #[test]
    fn no_record_still_carries_a_source() -> Result<(), ModelError> {
        let f = Fact::new(
            Iri::new("ex:t")?,
            Iri::new("ex:assignee")?,
            Term::NoRecord,
            src("r1", "L3")?,
        );
        assert_eq!(f.source().record().as_str(), "r1");
        Ok(())
    }

    #[test]
    fn blank_basis_statement_is_rejected() {
        assert_eq!(Basis::statement(" \n"), Err(ModelError::EmptyBasis));
        assert!(Basis::statement("同じ人物と議事録に明記").is_ok());
    }
}
