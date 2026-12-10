use std::collections::HashSet;
use std::error::Error;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;

use ontologic_core::{
    Store,
    backend::{Backend, NewRecord, ProposalState},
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
        eprintln!("標準入力が端末に接続されていないため、標準語彙の初回投入を省略します。");
        return Ok(());
    }
    let workspace = std::env::current_dir()?.join(".ontologic");
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(initialize_workspace(&workspace, |prompt| {
            ask_approver(prompt, &mut io::stdin().lock(), &mut io::stderr().lock())
        }))
}

enum Prompt<'a> {
    Install(&'a str),
    Recover,
}

enum Approval {
    Defer,
    Restart,
    Confirm(Approver),
}

async fn initialize_workspace(
    workspace: &Path,
    mut approve: impl FnMut(Prompt<'_>) -> Result<Approval, Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let store_path = workspace.join("vocabulary");
    let quads = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(STANDARD_VOCABULARY)
        .collect::<Result<Vec<_>, _>>()?;
    let version = vocabulary_version(&quads)?;
    let (store, mut approved) = if store_path.try_exists()? {
        (Store::open(&store_path)?, None)
    } else {
        let Approval::Confirm(approver) = approve(Prompt::Install(&version))? else {
            return Ok(());
        };
        std::fs::create_dir_all(&store_path)?;
        (Store::open(&store_path)?, Some(approver))
    };

    // Check under the store lock, including when another startup created it during the prompt.
    if store
        .changes(None)
        .await?
        .iter()
        .any(|change| change.proposed_by.as_str() == PROPOSER)
    {
        return Ok(());
    }
    let pending = store
        .proposals(ProposalState::Open)
        .await?
        .into_iter()
        .filter(|proposal| proposal.proposed_by.as_str() == PROPOSER)
        .collect::<Vec<_>>();
    let proposer = Actor::agent(PROPOSER)?;
    if let Some(proposal) = pending.first() {
        match approve(Prompt::Recover)? {
            Approval::Defer => return Ok(()),
            Approval::Restart => {
                for proposal in pending {
                    store.withdraw(proposal.id, &proposer).await?;
                }
                approved = None;
            }
            Approval::Confirm(approver) => {
                let change = store
                    .confirm(proposal.id, &approver)
                    .await
                    .map_err(|error| format!("標準語彙の提案を確定できませんでした。({error})"))?;
                eprintln!(
                    "中断した標準語彙の提案をストアの版 {} として確定しました。",
                    change.version.0
                );
                return Ok(());
            }
        }
    }
    let approver = match approved {
        Some(approver) => approver,
        None => {
            let Approval::Confirm(approver) = approve(Prompt::Install(&version))? else {
                return Ok(());
            };
            approver
        }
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
    let proposal = store.propose(&proposer, candidates).await?;
    let change = store
        .confirm(proposal, &approver)
        .await
        .map_err(|error| format!("標準語彙の提案を確定できませんでした。({error})"))?;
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

fn ask_approver(
    prompt: Prompt<'_>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<Approval, Box<dyn Error>> {
    match prompt {
        Prompt::Install(version) => {
            writeln!(output, "標準語彙 v{version} を確定してよいですか？")?;
        }
        Prompt::Recover => loop {
            write!(
                output,
                "中断した標準語彙の提案があります。確定するには y、取り下げてやり直すには r、見送るには空欄を入力してください: "
            )?;
            output.flush()?;
            let mut choice = String::new();
            input.read_line(&mut choice)?;
            match choice.trim() {
                "" => return Ok(Approval::Defer),
                "r" => return Ok(Approval::Restart),
                "y" => break,
                _ => {}
            }
        },
    }

    loop {
        write!(
            output,
            "承認する場合は承認者 ID を入力してください（空欄で見送り）: "
        )?;
        output.flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        let approver_id = answer.trim();
        if approver_id.is_empty() {
            return Ok(Approval::Defer);
        }
        if approver_id == PROPOSER {
            writeln!(output, "提案者と承認者には別の ID が必要です。")?;
            continue;
        }
        return Ok(Approval::Confirm(Approver::human(Actor::human(
            approver_id,
        )?)?));
    }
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

    impl Workspace {
        fn new() -> Result<Self, Box<dyn Error>> {
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let path = std::env::temp_dir()
                .join(format!("ontologic-vocab-{}-{nonce}", std::process::id()));
            std::fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    fn test_approval() -> Result<Approval, Box<dyn Error>> {
        Ok(Approval::Confirm(Approver::human(Actor::human(
            "test-owner",
        )?)?))
    }

    #[test]
    fn startup_confirms_standard_vocabulary_once() -> Result<(), Box<dyn Error>> {
        let workspace = Workspace::new()?;
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let directory = workspace.0.join(".ontologic");
                let store_path = directory.join("vocabulary");
                initialize_workspace(&directory, |_| Ok(Approval::Defer)).await?;
                assert!(!directory.exists());

                initialize_workspace(&directory, |prompt| {
                    assert!(matches!(prompt, Prompt::Install(version) if !version.is_empty()));
                    test_approval()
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

                initialize_workspace(&directory, |_| panic!("承認済みの語彙を再提案しました"))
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

    #[test]
    fn interrupted_proposal_is_recovered_without_duplication() -> Result<(), Box<dyn Error>> {
        for restart in [false, true] {
            let workspace = Workspace::new()?;
            let store_path = workspace.0.join("vocabulary");
            tokio::runtime::Builder::new_current_thread()
                .build()?
                .block_on(async {
                    let failure = initialize_workspace(&workspace.0, |_| {
                        Ok(Approval::Confirm(Approver::human(Actor::human(PROPOSER)?)?))
                    })
                    .await;
                    assert!(failure.is_err());
                    let store = Store::open(&store_path)?;
                    assert!(store.changes(None).await?.is_empty());
                    let pending = store.proposals(ProposalState::Open).await?;
                    assert_eq!(pending.len(), 1);
                    let original = pending[0].id;
                    drop(store);

                    for _ in 0..2 {
                        initialize_workspace(&workspace.0, |prompt| {
                            assert!(matches!(prompt, Prompt::Recover));
                            Ok(Approval::Defer)
                        })
                        .await?;
                        assert_eq!(
                            Store::open(&store_path)?
                                .proposals(ProposalState::Open)
                                .await?,
                            pending
                        );
                    }

                    initialize_workspace(&workspace.0, |prompt| match prompt {
                        Prompt::Recover if restart => Ok(Approval::Restart),
                        Prompt::Recover | Prompt::Install(_) => test_approval(),
                    })
                    .await?;
                    let store = Store::open(&store_path)?;
                    assert!(store.proposals(ProposalState::Open).await?.is_empty());
                    let changes = store.changes(None).await?;
                    assert_eq!(changes.len(), 1);
                    assert_eq!(changes[0].decided_by.as_str(), "test-owner");
                    if restart {
                        assert_ne!(changes[0].proposal, original);
                        let withdrawn = store.proposals(ProposalState::Withdrawn).await?;
                        assert_eq!(withdrawn.len(), 1);
                        assert_eq!(withdrawn[0].id, original);
                    } else {
                        assert_eq!(changes[0].proposal, original);
                    }
                    Ok::<(), Box<dyn Error>>(())
                })?;
        }
        Ok(())
    }

    #[test]
    fn approver_can_retry_after_entering_proposer_id() -> Result<(), Box<dyn Error>> {
        let input = format!("{PROPOSER}\ntest-owner\n");
        let mut output = Vec::new();
        let result = ask_approver(Prompt::Install("1"), &mut input.as_bytes(), &mut output)?;
        assert!(matches!(result, Approval::Confirm(by) if by.id().as_str() == "test-owner"));
        assert!(String::from_utf8(output)?.contains("別の ID"));
        Ok(())
    }

    #[test]
    fn nested_stores_can_coexist_and_lock_independently() -> Result<(), Box<dyn Error>> {
        let workspace = Workspace::new()?;
        let parent = workspace.0.join(".ontologic");
        let child = parent.join("vocabulary");
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                initialize_workspace(&parent, |_| test_approval()).await?;
                let vocabulary = Store::open(&child)?;
                assert!(Store::open(&child).is_err());
                for command in ["issues", "proposals"] {
                    let output =
                        ontologic_core::run_issue_workflow(&workspace.0, &[command.to_owned()])?;
                    assert!(output.is_empty(), "{output}");
                }
                let issues = Store::open(&parent)?;
                assert!(Store::open(&parent).is_err());
                assert!(issues.facts(&FactQuery::default(), None).await?.is_empty());
                drop(vocabulary);
                let vocabulary = Store::open(&child)?;
                assert_eq!(vocabulary.changes(None).await?.len(), 1);
                assert!(
                    !vocabulary
                        .facts(&FactQuery::default(), None)
                        .await?
                        .is_empty()
                );
                Ok(())
            })
    }
}
