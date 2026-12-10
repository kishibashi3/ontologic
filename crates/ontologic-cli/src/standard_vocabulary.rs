use std::collections::HashSet;
use std::error::Error;
use std::io::{self, IsTerminal, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use ontologic_core::{
    Actor, Approver, Candidate, Fact, Iri, Literal, Location, NewRecord, RecordId, Store, Term,
    Timestamp,
};
use oxigraph::io::{RdfFormat, RdfParser};
use oxigraph::model::{NamedOrBlankNode, Quad, Term as RdfTerm};
use sha2::{Digest, Sha256};

use crate::STANDARD_VOCABULARY;

const ORIGIN: &str = "vocab/ontologic-pm.ttl";
const ONTOLOGY: &str = "https://vocab.u-biosis.com/ontologic/pm";
const VERSION_INFO: &str = "http://www.w3.org/2002/07/owl#versionInfo";
const PROPOSER: &str = "agent:ontologic:standard-vocabulary";

pub(crate) fn initialize() -> Result<(), Box<dyn Error>> {
    let workspace = std::env::current_dir()?.join(".ontologic");
    std::fs::create_dir_all(&workspace)?;
    let store = Store::open(workspace.join("vocabulary"))?;

    if store
        .changes(None)?
        .iter()
        .any(|change| change.proposed_by.0 == PROPOSER)
    {
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        eprintln!("標準語彙は未確定です。確定には端末からの起動が必要です。");
        return Ok(());
    }

    let quads = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(STANDARD_VOCABULARY)
        .collect::<Result<Vec<_>, _>>()?;
    let version = vocabulary_version(&quads)?;
    let Some(approver) = ask_approver(&version)? else {
        return Ok(());
    };
    let record = RecordId(format!("sha256:{:x}", Sha256::digest(STANDARD_VOCABULARY)));
    let record = store.register_record(NewRecord {
        id: record,
        content: STANDARD_VOCABULARY.to_vec(),
        origin: ORIGIN.into(),
        registered_at: Timestamp(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)?
                .as_secs()
                .try_into()?,
        ),
    })?;
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for quad in quads {
        let fact = sourced_fact(&store, &record, quad)?;
        if seen.insert(fact.key()) {
            candidates.push(Candidate::AddFact(fact));
        }
    }
    let proposal = store.propose(&Actor::agent(PROPOSER), candidates)?;
    let change = store.confirm(proposal, &approver)?;
    eprintln!(
        "標準語彙 v{version} をストアの版 {} として確定しました。",
        change.version.0
    );
    Ok(())
}

fn vocabulary_version(quads: &[Quad]) -> Result<String, Box<dyn Error>> {
    let mut versions = quads.iter().filter(|quad| {
        matches!(&quad.subject, NamedOrBlankNode::NamedNode(node) if node.as_str() == ONTOLOGY)
            && quad.predicate.as_str() == VERSION_INFO
    });
    if let Some(Quad {
        object: RdfTerm::Literal(version),
        ..
    }) = versions.next()
        && versions.next().is_none()
        && !version.value().trim().is_empty()
    {
        return Ok(version.value().to_owned());
    }
    Err("同梱語彙の owl:versionInfo を特定できません。".into())
}

fn sourced_fact(store: &Store, record: &RecordId, quad: Quad) -> Result<Fact, Box<dyn Error>> {
    let NamedOrBlankNode::NamedNode(subject) = quad.subject else {
        return Err("同梱語彙の主語には IRI が必要です。".into());
    };
    let object = match quad.object {
        RdfTerm::NamedNode(node) => Term::Iri(Iri::new(node.into_string())),
        RdfTerm::Literal(literal) => Term::Literal(Literal {
            lexical: literal.value().to_owned(),
            language: literal.language().map(str::to_owned),
            datatype: Some(Iri::new(literal.datatype().as_str())),
        }),
        _ => return Err("同梱語彙の目的語には IRI またはリテラルが必要です。".into()),
    };
    let source = store.source(record, Location(subject.as_str().to_owned()))?;
    Ok(Fact::new(
        Iri::new(subject.into_string()),
        Iri::new(quad.predicate.into_string()),
        object,
        source,
    ))
}

fn ask_approver(version: &str) -> Result<Option<Approver>, Box<dyn Error>> {
    eprint!(
        "標準語彙 v{version} を確定してよいですか？ 承認する場合は承認者 ID を入力してください（空欄で見送り）: "
    );
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    let approver_id = answer.trim();
    if approver_id.is_empty() {
        return Ok(None);
    }
    if approver_id == PROPOSER {
        return Err("提案者と承認者には別の ID が必要です。".into());
    }
    Ok(Some(Approver::human(Actor::human(approver_id))?))
}
