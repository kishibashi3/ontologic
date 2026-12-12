//! 提案・衝突・接続の根拠の保存形（JSON）。Oxigraph アダプタが、候補（`Candidate`）と根拠（`Basis`）を
//! 文字列のプロパティとして持つために使う。写し方はアダプタの内部で、`Backend` の外には出さない。
//!
//! 読み戻した値の `Source` は、書き込んだときに `Store` が登録を確かめたものを作り直す。

use serde::{Deserialize, Serialize};

use crate::backend::{BackendError, RawBasis, RawSource};
use crate::model::{
    Basis, Candidate, Fact, IndividualId, Iri, LinkId, Literal, Location, Namespace, RecordId,
    Source, SplitPart, SplitSpec, Term, TypeChange, TypeId, TypeSplitPart, TypeSplitSpec,
};

#[derive(Serialize, Deserialize)]
struct WSource {
    record: String,
    location: String,
}

#[derive(Serialize, Deserialize)]
enum WTerm {
    Iri(String),
    Plain(String),
    Lang { value: String, lang: String },
    Typed { value: String, datatype: String },
    NoRecord,
}

#[derive(Serialize, Deserialize)]
enum WBasis {
    Source(WSource),
    Statement(String),
}

#[derive(Serialize, Deserialize)]
struct WFact {
    s: String,
    p: String,
    o: WTerm,
    src: WSource,
}

#[derive(Serialize, Deserialize)]
struct WInd {
    ns: String,
    local: String,
}

#[derive(Serialize, Deserialize)]
enum WCandidate {
    Add(WFact),
    Retract {
        key: WFact,
        basis: WSource,
    },
    Type {
        type_id: String,
        add: Vec<WFact>,
        retract: Vec<WFact>,
        basis: WSource,
    },
    Claim {
        a: WInd,
        b: WInd,
        basis: WBasis,
    },
    Revoke {
        link: u64,
        basis: WBasis,
    },
    Split {
        individual: WInd,
        parts: Vec<WPart>,
        basis: WBasis,
    },
    SplitType {
        ty: String,
        parts: Vec<WTypePart>,
        basis: WBasis,
    },
}

#[derive(Serialize, Deserialize)]
struct WPart {
    id: WInd,
    facts: Vec<WFact>,
}

#[derive(Serialize, Deserialize)]
struct WTypePart {
    id: String,
    facts: Vec<WFact>,
}

#[derive(Serialize, Deserialize)]
struct WConflictPayload {
    candidates: Vec<WCandidate>,
    basis: Vec<WBasis>,
}

fn bad<E: std::fmt::Display>(e: E) -> BackendError {
    BackendError::Storage(format!("保存形の解釈に失敗: {e}"))
}

fn w_source(s: &Source) -> WSource {
    WSource {
        record: s.record().as_str().to_string(),
        location: s.location().as_str().to_string(),
    }
}

fn w_term(t: &Term) -> WTerm {
    match t {
        Term::Iri(i) => WTerm::Iri(i.as_str().to_string()),
        Term::Literal(Literal::Plain(v)) => WTerm::Plain(v.clone()),
        Term::Literal(Literal::Lang { value, lang }) => WTerm::Lang {
            value: value.clone(),
            lang: lang.clone(),
        },
        Term::Literal(Literal::Typed { value, datatype }) => WTerm::Typed {
            value: value.clone(),
            datatype: datatype.as_str().to_string(),
        },
        Term::NoRecord => WTerm::NoRecord,
    }
}

fn w_fact(f: &Fact) -> WFact {
    WFact {
        s: f.subject().as_str().to_string(),
        p: f.predicate().as_str().to_string(),
        o: w_term(f.object()),
        src: w_source(f.source()),
    }
}

fn w_basis(b: &Basis) -> WBasis {
    match b {
        Basis::Source(s) => WBasis::Source(w_source(s)),
        Basis::Statement(t) => WBasis::Statement(t.clone()),
    }
}

fn w_ind(i: &IndividualId) -> WInd {
    WInd {
        ns: i.namespace().as_str().to_string(),
        local: i.local().to_string(),
    }
}

fn w_candidate(c: &Candidate) -> WCandidate {
    match c {
        Candidate::AddFact(f) => WCandidate::Add(w_fact(f)),
        Candidate::Retract { key, basis } => WCandidate::Retract {
            key: w_fact(key.fact()),
            basis: w_source(basis),
        },
        Candidate::ChangeType(t) => WCandidate::Type {
            type_id: t.type_id.as_str().to_string(),
            add: t.add.iter().map(w_fact).collect(),
            retract: t.retract.iter().map(|k| w_fact(k.fact())).collect(),
            basis: w_source(&t.basis),
        },
        Candidate::ClaimIdentity { a, b, basis } => WCandidate::Claim {
            a: w_ind(a),
            b: w_ind(b),
            basis: w_basis(basis),
        },
        Candidate::RevokeIdentity { link, basis } => WCandidate::Revoke {
            link: link.0,
            basis: w_basis(basis),
        },
        Candidate::SplitType(s) => WCandidate::SplitType {
            ty: s.ty.as_str().to_owned(),
            parts: s
                .parts
                .iter()
                .map(|p| WTypePart {
                    id: p.id.as_str().to_owned(),
                    facts: p.facts.iter().map(|k| w_fact(k.fact())).collect(),
                })
                .collect(),
            basis: w_basis(&s.basis),
        },
        Candidate::Split(s) => WCandidate::Split {
            individual: w_ind(&s.individual),
            parts: s
                .parts
                .iter()
                .map(|p| WPart {
                    id: w_ind(&p.id),
                    facts: p.facts.iter().map(|k| w_fact(k.fact())).collect(),
                })
                .collect(),
            basis: w_basis(&s.basis),
        },
    }
}

fn source(s: WSource) -> Result<Source, BackendError> {
    Ok(Source::issue(
        RecordId::new(s.record).map_err(bad)?,
        Location::new(s.location).map_err(bad)?,
    ))
}

fn term(t: WTerm) -> Result<Term, BackendError> {
    Ok(match t {
        WTerm::Iri(i) => Term::Iri(Iri::new(i).map_err(bad)?),
        WTerm::Plain(v) => Term::Literal(Literal::Plain(v)),
        WTerm::Lang { value, lang } => Term::Literal(Literal::Lang { value, lang }),
        WTerm::Typed { value, datatype } => Term::Literal(Literal::Typed {
            value,
            datatype: Iri::new(datatype).map_err(bad)?,
        }),
        WTerm::NoRecord => Term::NoRecord,
    })
}

fn fact(f: WFact) -> Result<Fact, BackendError> {
    Ok(Fact::new(
        Iri::new(f.s).map_err(bad)?,
        Iri::new(f.p).map_err(bad)?,
        term(f.o)?,
        source(f.src)?,
    ))
}

fn basis(b: WBasis) -> Result<Basis, BackendError> {
    Ok(match b {
        WBasis::Source(s) => Basis::Source(source(s)?),
        WBasis::Statement(t) => Basis::Statement(t),
    })
}

fn ind(i: WInd) -> Result<IndividualId, BackendError> {
    IndividualId::new(Namespace::new(i.ns).map_err(bad)?, i.local).map_err(bad)
}

fn candidate(c: WCandidate) -> Result<Candidate, BackendError> {
    Ok(match c {
        WCandidate::Add(f) => Candidate::AddFact(fact(f)?),
        WCandidate::Retract { key, basis } => Candidate::Retract {
            key: fact(key)?.key(),
            basis: source(basis)?,
        },
        WCandidate::Type {
            type_id,
            add,
            retract,
            basis,
        } => Candidate::ChangeType(TypeChange {
            type_id: TypeId::new(type_id).map_err(bad)?,
            add: add.into_iter().map(fact).collect::<Result<_, _>>()?,
            retract: retract
                .into_iter()
                .map(|f| fact(f).map(|f| f.key()))
                .collect::<Result<_, _>>()?,
            basis: source(basis)?,
        }),
        WCandidate::Claim { a, b, basis: bs } => Candidate::ClaimIdentity {
            a: ind(a)?,
            b: ind(b)?,
            basis: basis(bs)?,
        },
        WCandidate::Revoke { link, basis: bs } => Candidate::RevokeIdentity {
            link: LinkId(link),
            basis: basis(bs)?,
        },
        WCandidate::SplitType {
            ty,
            parts,
            basis: bs,
        } => Candidate::SplitType(TypeSplitSpec {
            ty: Iri::new(ty).map_err(bad)?,
            parts: parts
                .into_iter()
                .map(|p| {
                    Ok(TypeSplitPart {
                        id: Iri::new(p.id).map_err(bad)?,
                        facts: p
                            .facts
                            .into_iter()
                            .map(|f| fact(f).map(|f| f.key()))
                            .collect::<Result<_, BackendError>>()?,
                    })
                })
                .collect::<Result<_, BackendError>>()?,
            basis: basis(bs)?,
        }),
        WCandidate::Split {
            individual,
            parts,
            basis: bs,
        } => Candidate::Split(SplitSpec {
            individual: ind(individual)?,
            parts: parts
                .into_iter()
                .map(|p| {
                    Ok(SplitPart {
                        id: ind(p.id)?,
                        facts: p
                            .facts
                            .into_iter()
                            .map(|f| fact(f).map(|f| f.key()))
                            .collect::<Result<_, BackendError>>()?,
                    })
                })
                .collect::<Result<_, BackendError>>()?,
            basis: basis(bs)?,
        }),
    })
}

pub(crate) fn encode_candidates(cs: &[Candidate]) -> Result<String, BackendError> {
    let w: Vec<WCandidate> = cs.iter().map(w_candidate).collect();
    serde_json::to_string(&w).map_err(bad)
}

pub(crate) fn decode_candidates(s: &str) -> Result<Vec<Candidate>, BackendError> {
    let w: Vec<WCandidate> = serde_json::from_str(s).map_err(bad)?;
    w.into_iter().map(candidate).collect()
}

pub(crate) fn encode_conflict_payload(
    candidates: &[Candidate],
    bases: &[Basis],
) -> Result<String, BackendError> {
    let p = WConflictPayload {
        candidates: candidates.iter().map(w_candidate).collect(),
        basis: bases.iter().map(w_basis).collect(),
    };
    serde_json::to_string(&p).map_err(bad)
}

pub(crate) fn decode_conflict_payload(
    s: &str,
) -> Result<(Vec<Candidate>, Vec<Basis>), BackendError> {
    let p: WConflictPayload = serde_json::from_str(s).map_err(bad)?;
    let c = p
        .candidates
        .into_iter()
        .map(candidate)
        .collect::<Result<_, _>>()?;
    let b = p.basis.into_iter().map(basis).collect::<Result<_, _>>()?;
    Ok((c, b))
}

pub(crate) fn encode_basis(b: &Basis) -> Result<String, BackendError> {
    serde_json::to_string(&w_basis(b)).map_err(bad)
}

pub(crate) fn decode_basis(s: &str) -> Result<Basis, BackendError> {
    let w: WBasis = serde_json::from_str(s).map_err(bad)?;
    basis(w)
}

/// 接続の根拠を、記録の登録を確かめる前の生の値で読む（`Store` が確かめて `Basis` にする）。
pub(crate) fn decode_raw_basis(s: &str) -> Result<RawBasis, BackendError> {
    let w: WBasis = serde_json::from_str(s).map_err(bad)?;
    Ok(match w {
        WBasis::Source(s) => RawBasis::Source(RawSource {
            record: RecordId::new(s.record).map_err(bad)?,
            location: s.location,
        }),
        WBasis::Statement(t) => RawBasis::Statement(t),
    })
}
