use std::collections::HashSet;
use std::error::Error;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

use ontologic_core::{
    Store,
    backend::{Backend, NewRecord},
    model::{Actor, Approver, Candidate, Fact, Iri, Literal, Location, RecordId, Term},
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
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    let workspace = std::env::current_dir()?.join(".ontologic");
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(initialize_workspace(&workspace, ask_approver))
}

async fn initialize_workspace(
    workspace: &Path,
    approve: impl FnOnce(&str) -> Result<Option<Approver>, Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let store_path = workspace.join("vocabulary");
    std::fs::create_dir_all(&store_path)?;
    let store = Store::open(store_path)?;
    if store
        .changes(None)
        .await?
        .iter()
        .any(|change| change.proposed_by.as_str() == PROPOSER)
    {
        return Ok(());
    }

    let quads = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(STANDARD_VOCABULARY)
        .collect::<Result<Vec<_>, _>>()?;
    let version = vocabulary_version(&quads)?;
    let Some(approver) = approve(&version)? else {
        return Ok(());
    };
    let record = store
        .register_record(NewRecord {
            body: STANDARD_VOCABULARY.to_vec(),
            origin: ORIGIN.into(),
            content_hash: format!("{:x}", Sha256::digest(STANDARD_VOCABULARY)),
        })
        .await?;
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for quad in quads {
        let fact = sourced_fact(&store, &record, quad).await?;
        if seen.insert(fact.key()) {
            candidates.push(Candidate::AddFact(fact));
        }
    }
    let proposal = store.propose(&Actor::agent(PROPOSER)?, candidates).await?;
    let change = store.confirm(proposal, &approver).await?;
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

async fn sourced_fact(
    store: &Store<impl Backend>,
    record: &RecordId,
    quad: Quad,
) -> Result<Fact, Box<dyn Error>> {
    let NamedOrBlankNode::NamedNode(subject) = quad.subject else {
        return Err("同梱語彙の主語には IRI が必要です。".into());
    };
    let object = match quad.object {
        RdfTerm::NamedNode(node) => Term::Iri(Iri::new(node.into_string())?),
        RdfTerm::Literal(literal) => {
            let value = literal.value().to_owned();
            let literal = match literal.language() {
                Some(lang) => Literal::Lang {
                    value,
                    lang: lang.to_owned(),
                },
                None if literal.datatype() == oxigraph::model::vocab::xsd::STRING => {
                    Literal::Plain(value)
                }
                None => Literal::Typed {
                    value,
                    datatype: Iri::new(literal.datatype().as_str())?,
                },
            };
            Term::Literal(literal)
        }
        _ => return Err("同梱語彙の目的語には IRI またはリテラルが必要です。".into()),
    };
    let source = store
        .source(record, Location::new(subject.as_str())?)
        .await?;
    Ok(Fact::new(
        Iri::new(subject.into_string())?,
        Iri::new(quad.predicate.into_string())?,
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
    Ok(Some(Approver::human(Actor::human(approver_id)?)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ontologic_core::{backend::FactQuery, model::VersionNo};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Workspace(PathBuf);

    impl Drop for Workspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn startup_confirms_standard_vocabulary_once() -> Result<(), Box<dyn Error>> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path =
            std::env::temp_dir().join(format!("ontologic-vocab-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path)?;
        let workspace = Workspace(path);
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store_path = workspace.0.join("vocabulary");
                initialize_workspace(&workspace.0, |_| Ok(None)).await?;
                assert!(Store::open(&store_path)?.changes(None).await?.is_empty());

                initialize_workspace(&workspace.0, |version| {
                    assert!(!version.is_empty());
                    Ok(Some(Approver::human(Actor::human("test-owner")?)?))
                })
                .await?;

                let store = Store::open(&store_path)?;
                let changes = store.changes(None).await?;
                assert_eq!(changes.len(), 1);
                assert_eq!(changes[0].version, VersionNo(1));
                assert_eq!(changes[0].proposed_by.as_str(), PROPOSER);
                assert_eq!(changes[0].decided_by.as_str(), "test-owner");
                let facts = store.facts(&FactQuery::default(), None).await?;
                for class in [
                    "Person",
                    "Organization",
                    "Meeting",
                    "Decision",
                    "ActionItem",
                    "Issue",
                    "Risk",
                    "Deliverable",
                    "Document",
                    "ChangeRequest",
                ] {
                    let subject = Iri::new(format!("{ONTOLOGY}#{class}"))?;
                    let class_iri =
                        Term::Iri(Iri::new("http://www.w3.org/2000/01/rdf-schema#Class")?);
                    let matching: Vec<_> = facts
                        .iter()
                        .filter(|row| {
                            row.fact.subject() == &subject
                                && row.fact.predicate().as_str()
                                    == "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
                                && row.fact.object() == &class_iri
                        })
                        .collect();
                    assert_eq!(matching.len(), 1, "{class}");
                    let source = matching[0].fact.source();
                    assert_eq!(source.location().as_str(), subject.as_str());
                    let record = store.record(source.record()).await?;
                    assert_eq!(record.body, STANDARD_VOCABULARY);
                    assert_eq!(record.origin, ORIGIN);
                }
                drop(store);

                initialize_workspace(&workspace.0, |_| panic!("承認済みの語彙を再提案しました"))
                    .await?;
                let reopened = Store::open(&store_path)?;
                assert_eq!(reopened.changes(None).await?, changes);
                let keys = |rows: Vec<ontologic_core::StoredFact>| {
                    rows.into_iter().map(|row| row.key).collect::<HashSet<_>>()
                };
                assert_eq!(
                    keys(reopened.facts(&FactQuery::default(), None).await?),
                    keys(facts)
                );
                Ok(())
            })
    }
}
