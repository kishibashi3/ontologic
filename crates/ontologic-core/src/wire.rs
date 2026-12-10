//! 提案・衝突・根拠の保存形（JSON）。バックエンドは中身を解釈しない不透明な文字列として持つ。
//! 読み戻したとき、`Store` が記録の登録を確かめて `Source` を作り直す（二重の網）。

use serde::{Deserialize, Serialize};

use crate::backend::Backend;
use crate::error::Error;
use crate::model::RawBasis;
use crate::types::{
    Basis, Candidate, Fact, FactKey, IndividualId, Iri, LinkId, Literal, Location, Namespace,
    RawSource, RecordId, Source, Term, TypeChange, TypeId,
};

#[derive(Serialize, Deserialize)]
pub(crate) struct WSource {
    record: String,
    location: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum WTerm {
    Iri(String),
    Lit {
        lex: String,
        lang: Option<String>,
        dt: Option<String>,
    },
    NoRecord,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum WBasis {
    Source(WSource),
    Statement(String),
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WFact {
    s: String,
    p: String,
    o: WTerm,
    src: WSource,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WInd {
    ns: String,
    local: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum WCandidate {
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
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WConflictPayload {
    pub candidates: Vec<WCandidate>,
    pub basis: Vec<WBasis>,
}

fn w_source(s: &Source) -> WSource {
    WSource {
        record: s.record().0.clone(),
        location: s.location().0.clone(),
    }
}

fn w_term(t: &Term) -> WTerm {
    match t {
        Term::Iri(i) => WTerm::Iri(i.0.clone()),
        Term::Literal(l) => WTerm::Lit {
            lex: l.lexical.clone(),
            lang: l.language.clone(),
            dt: l.datatype.as_ref().map(|d| d.0.clone()),
        },
        Term::NoRecord => WTerm::NoRecord,
    }
}

fn w_fact(f: &Fact) -> WFact {
    WFact {
        s: f.subject().0.clone(),
        p: f.predicate().0.clone(),
        o: w_term(f.object()),
        src: w_source(f.source()),
    }
}

fn w_key(k: &FactKey) -> WFact {
    let (s, p, o, r, l) = k.parts();
    WFact {
        s: s.0.clone(),
        p: p.0.clone(),
        o: w_term(o),
        src: WSource {
            record: r.0.clone(),
            location: l.0.clone(),
        },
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

pub(crate) fn w_candidate(c: &Candidate) -> WCandidate {
    match c {
        Candidate::AddFact(f) => WCandidate::Add(w_fact(f)),
        Candidate::Retract { key, basis } => WCandidate::Retract {
            key: w_key(key),
            basis: w_source(basis),
        },
        Candidate::ChangeType(t) => WCandidate::Type {
            type_id: t.type_id.0.clone(),
            add: t.add.iter().map(w_fact).collect(),
            retract: t.retract.iter().map(w_key).collect(),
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
    }
}

fn json_err(e: &serde_json::Error) -> Error {
    Error::Backend(format!("保存形の解釈に失敗: {e}"))
}

pub(crate) fn encode_candidates(cs: &[Candidate]) -> Result<String, Error> {
    let w: Vec<WCandidate> = cs.iter().map(w_candidate).collect();
    serde_json::to_string(&w).map_err(|e| json_err(&e))
}

pub(crate) fn encode_conflict_payload(
    candidates: &[Candidate],
    basis: &[Basis],
) -> Result<String, Error> {
    let p = WConflictPayload {
        candidates: candidates.iter().map(w_candidate).collect(),
        basis: basis.iter().map(w_basis).collect(),
    };
    serde_json::to_string(&p).map_err(|e| json_err(&e))
}

/// バックエンドが接続の根拠を保存するために使う。
pub(crate) fn basis_to_json(b: &Basis) -> Result<String, Error> {
    serde_json::to_string(&w_basis(b)).map_err(|e| json_err(&e))
}

pub(crate) fn raw_basis_from_json(s: &str) -> Result<RawBasis, Error> {
    let w: WBasis = serde_json::from_str(s).map_err(|e| json_err(&e))?;
    Ok(match w {
        WBasis::Source(s) => RawBasis::Source(RawSource {
            record: RecordId(s.record),
            location: s.location,
        }),
        WBasis::Statement(t) => RawBasis::Statement(t),
    })
}

/// 読み戻した値から `Source` を作り直す。記録が未登録なら `UnknownRecord`。
pub(crate) struct Decoder<'a> {
    pub backend: &'a dyn Backend,
}

impl Decoder<'_> {
    pub(crate) fn source(&self, record: &RecordId, location: &str) -> Result<Source, Error> {
        match self.backend.record(record)? {
            Some(_) => Ok(Source::issue(record.clone(), Location(location.to_string()))),
            None => Err(Error::UnknownRecord(record.clone())),
        }
    }

    pub(crate) fn raw_source(&self, s: &RawSource) -> Result<Source, Error> {
        self.source(&s.record, &s.location)
    }

    fn w_source(&self, s: WSource) -> Result<Source, Error> {
        self.source(&RecordId(s.record), &s.location)
    }

    fn term(t: WTerm) -> Term {
        match t {
            WTerm::Iri(i) => Term::Iri(Iri(i)),
            WTerm::Lit { lex, lang, dt } => Term::Literal(Literal {
                lexical: lex,
                language: lang,
                datatype: dt.map(Iri),
            }),
            WTerm::NoRecord => Term::NoRecord,
        }
    }

    fn fact(&self, f: WFact) -> Result<Fact, Error> {
        Ok(Fact::new(
            Iri(f.s),
            Iri(f.p),
            Self::term(f.o),
            self.w_source(f.src)?,
        ))
    }

    fn key(f: WFact) -> FactKey {
        FactKey::from_parts(
            Iri(f.s),
            Iri(f.p),
            Self::term(f.o),
            RecordId(f.src.record),
            Location(f.src.location),
        )
    }

    pub(crate) fn basis_w(&self, b: WBasis) -> Result<Basis, Error> {
        Ok(match b {
            WBasis::Source(s) => Basis::Source(self.w_source(s)?),
            WBasis::Statement(t) => Basis::Statement(t),
        })
    }

    pub(crate) fn raw_basis(&self, b: RawBasis) -> Result<Basis, Error> {
        Ok(match b {
            RawBasis::Source(s) => Basis::Source(self.raw_source(&s)?),
            RawBasis::Statement(t) => Basis::Statement(t),
        })
    }

    fn ind(i: WInd) -> Result<IndividualId, Error> {
        IndividualId::new(Namespace::new(i.ns)?, i.local)
    }

    pub(crate) fn candidate(&self, c: WCandidate) -> Result<Candidate, Error> {
        Ok(match c {
            WCandidate::Add(f) => Candidate::AddFact(self.fact(f)?),
            WCandidate::Retract { key, basis } => Candidate::Retract {
                key: Self::key(key),
                basis: self.w_source(basis)?,
            },
            WCandidate::Type {
                type_id,
                add,
                retract,
                basis,
            } => Candidate::ChangeType(TypeChange {
                type_id: TypeId(type_id),
                add: add
                    .into_iter()
                    .map(|f| self.fact(f))
                    .collect::<Result<_, _>>()?,
                retract: retract.into_iter().map(Self::key).collect(),
                basis: self.w_source(basis)?,
            }),
            WCandidate::Claim { a, b, basis } => Candidate::ClaimIdentity {
                a: Self::ind(a)?,
                b: Self::ind(b)?,
                basis: self.basis_w(basis)?,
            },
            WCandidate::Revoke { link, basis } => Candidate::RevokeIdentity {
                link: LinkId(link),
                basis: self.basis_w(basis)?,
            },
        })
    }

    pub(crate) fn candidates(&self, payload: &str) -> Result<Vec<Candidate>, Error> {
        let w: Vec<WCandidate> = serde_json::from_str(payload).map_err(|e| json_err(&e))?;
        w.into_iter().map(|c| self.candidate(c)).collect()
    }

    pub(crate) fn conflict_payload(
        &self,
        payload: &str,
    ) -> Result<(Vec<Candidate>, Vec<Basis>), Error> {
        let p: WConflictPayload = serde_json::from_str(payload).map_err(|e| json_err(&e))?;
        let c = p
            .candidates
            .into_iter()
            .map(|c| self.candidate(c))
            .collect::<Result<_, _>>()?;
        let b = p
            .basis
            .into_iter()
            .map(|b| self.basis_w(b))
            .collect::<Result<_, _>>()?;
        Ok((c, b))
    }
}
