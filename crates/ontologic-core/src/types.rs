//! 識別子・主体・出典・事実・提案の候補（`docs/library-api.md` §3・§4.1）。
//!
//! 出典のない事実は型で作れない（根の `CLAUDE.md`「規範の核」第 3 項）。`Source` の構築は
//! `Store::source` だけが行い、`Fact::new` は `Source` を必須の引数に取る。

use std::fmt;

use crate::error::Error;

/// 記録（取り込んだ原文）の識別子。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordId(pub String);

/// 記録の中の位置（`p.3`、`L10-L14` など）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Location(pub String);

/// 名前空間。同名でも名前空間が違えば別の個体（規範の核 第 4 項）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Namespace(String);

impl Namespace {
    /// 空でない名前空間を作る。
    ///
    /// # Errors
    /// 空文字列（空白だけを含む）のときは `Error::InvalidInput`。
    pub fn new(name: impl Into<String>) -> Result<Self, Error> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(Error::InvalidInput("名前空間が空".into()));
        }
        Ok(Namespace(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 個体の識別子。名前空間なしの構築関数は置かない。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IndividualId {
    ns: Namespace,
    local: String,
}

impl IndividualId {
    /// 名前空間つきの個体の識別子を作る。
    ///
    /// # Errors
    /// 局所名が空のときは `Error::InvalidInput`。
    pub fn new(ns: Namespace, local: impl Into<String>) -> Result<Self, Error> {
        let local = local.into();
        if local.trim().is_empty() {
            return Err(Error::InvalidInput("個体の局所名が空".into()));
        }
        Ok(IndividualId { ns, local })
    }

    #[must_use]
    pub fn namespace(&self) -> &Namespace {
        &self.ns
    }

    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    /// この個体を事実の主語に置くときの IRI。名前空間が違えば別の IRI になる。
    #[must_use]
    pub fn iri(&self) -> Iri {
        Iri(format!(
            "urn:ontologic:individual:{}:{}",
            escape(self.ns.as_str()),
            escape(&self.local)
        ))
    }

    /// 保存用の一意な文字列。
    pub(crate) fn key(&self) -> String {
        format!("{}\u{1f}{}", self.ns.0, self.local)
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        let (ns, local) = key.split_once('\u{1f}')?;
        Some(IndividualId {
            ns: Namespace(ns.to_string()),
            local: local.to_string(),
        })
    }
}

impl fmt::Display for IndividualId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.ns.0, self.local)
    }
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// 型の識別子。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(pub String);

impl TypeId {
    /// 型の定義を表す事実の主語。
    #[must_use]
    pub fn iri(&self) -> Iri {
        Iri(format!("urn:ontologic:type:{}", escape(&self.0)))
    }
}

/// 述語・型・個体の項。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Iri(pub String);

impl Iri {
    pub fn new(s: impl Into<String>) -> Self {
        Iri(s.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 確定のたびに 1 進む版。0 は何も確定していない状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct VersionNo(pub u64);

/// 提案の識別子。バックエンドが採番し、永続する。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProposalId(pub u64);
/// 確定（変更）の識別子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChangeId(pub u64);
/// 接続の識別子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkId(pub u64);
/// 衝突の識別子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConflictId(pub u64);

/// 主体の識別子。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActorId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    Human,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub id: ActorId,
    pub kind: ActorKind,
}

impl Actor {
    pub fn human(id: impl Into<String>) -> Self {
        Actor {
            id: ActorId(id.into()),
            kind: ActorKind::Human,
        }
    }

    pub fn agent(id: impl Into<String>) -> Self {
        Actor {
            id: ActorId(id.into()),
            kind: ActorKind::Agent,
        }
    }
}

/// 人の確認を経た承認者。`confirm`・`reject`・`resolve_conflict` はこの型だけを受ける。
///
/// 限界: ライブラリは主体が人であることを確かめられない。`ActorKind::Human` の申告を信用する
/// （`docs/library-api.md` §4.3）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approver(Actor);

impl Approver {
    /// # Errors
    /// `actor.kind` が `Human` でなければ `Error::NotHuman`。
    pub fn human(actor: Actor) -> Result<Approver, Error> {
        if actor.kind == ActorKind::Human {
            Ok(Approver(actor))
        } else {
            Err(Error::NotHuman)
        }
    }

    #[must_use]
    pub fn id(&self) -> &ActorId {
        &self.0.id
    }
}

/// 出典の位置を持たない文字列の取り出し側。バックエンドが返す生の出典。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RawSource {
    pub record: RecordId,
    pub location: String,
}

/// 登録済みの記録を指す出典。発行は `Store::source` だけ。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    record: RecordId,
    location: Location,
}

impl Source {
    pub(crate) fn issue(record: RecordId, location: Location) -> Self {
        Source { record, location }
    }

    #[must_use]
    pub fn record(&self) -> &RecordId {
        &self.record
    }

    #[must_use]
    pub fn location(&self) -> &Location {
        &self.location
    }

    pub(crate) fn raw(&self) -> RawSource {
        RawSource {
            record: self.record.clone(),
            location: self.location.0.clone(),
        }
    }
}

/// リテラル。文字列・言語タグつき・型つき。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Literal {
    pub lexical: String,
    pub language: Option<String>,
    pub datatype: Option<Iri>,
}

impl Literal {
    pub fn plain(s: impl Into<String>) -> Self {
        Literal {
            lexical: s.into(),
            language: None,
            datatype: None,
        }
    }
}

/// 事実の目的語。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Term {
    Iri(Iri),
    Literal(Literal),
    /// 「記録なし」。欠落を確かめたという値で、出典の欠落ではない。`NoRecord` の事実にも `Source` が要る。
    NoRecord,
}

impl Term {
    fn canonical(&self) -> String {
        match self {
            Term::Iri(i) => format!("I{}:{}", i.0.len(), i.0),
            Term::Literal(l) => {
                let lang = l.language.as_deref().unwrap_or("");
                let dt = l.datatype.as_ref().map_or("", |d| d.0.as_str());
                format!(
                    "L{}:{}{}:{}{}:{}",
                    l.lexical.len(),
                    l.lexical,
                    lang.len(),
                    lang,
                    dt.len(),
                    dt
                )
            }
            Term::NoRecord => "N".to_string(),
        }
    }
}

/// 事実の同一性（主語・述語・目的語・出典）。取り下げ・分解が指す。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FactKey {
    subject: Iri,
    predicate: Iri,
    object: Term,
    record: RecordId,
    location: Location,
}

impl FactKey {
    /// 保存用の一意な文字列（長さ接頭で区切る）。
    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "{}:{}{}:{}{}{}:{}{}:{}",
            self.subject.0.len(),
            self.subject.0,
            self.predicate.0.len(),
            self.predicate.0,
            self.object.canonical(),
            self.record.0.len(),
            self.record.0,
            self.location.0.len(),
            self.location.0
        )
    }

    #[must_use]
    pub fn subject(&self) -> &Iri {
        &self.subject
    }

    pub(crate) fn parts(&self) -> (&Iri, &Iri, &Term, &RecordId, &Location) {
        (
            &self.subject,
            &self.predicate,
            &self.object,
            &self.record,
            &self.location,
        )
    }

    pub(crate) fn from_parts(
        subject: Iri,
        predicate: Iri,
        object: Term,
        record: RecordId,
        location: Location,
    ) -> Self {
        FactKey {
            subject,
            predicate,
            object,
            record,
            location,
        }
    }
}

/// 出典つきの事実。構築関数は `Source` を必須の引数に取り、出典を省く経路を置かない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    subject: Iri,
    predicate: Iri,
    object: Term,
    source: Source,
}

impl Fact {
    #[must_use]
    pub fn new(subject: Iri, predicate: Iri, object: Term, source: Source) -> Fact {
        Fact {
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

    #[must_use]
    pub fn key(&self) -> FactKey {
        FactKey {
            subject: self.subject.clone(),
            predicate: self.predicate.clone(),
            object: self.object.clone(),
            record: self.source.record.clone(),
            location: self.source.location.clone(),
        }
    }
}

/// 根拠。出典、または説明。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Basis {
    Source(Source),
    Statement(String),
}

/// 型の追加・変更。定義を表す事実の追加と取り下げで表し、上書きしない。出典と版を持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeChange {
    pub type_id: TypeId,
    /// 追加する定義の事実。主語は `type_id.iri()` でなければならない。
    pub add: Vec<Fact>,
    pub retract: Vec<FactKey>,
    pub basis: Source,
}

/// 提案の中身。確定層に書き込む入口は `confirm` だけで、すべての変更がこれを通る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Candidate {
    AddFact(Fact),
    Retract {
        key: FactKey,
        basis: Source,
    },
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
}
