use std::collections::HashSet;
use std::error::Error;
use std::io::{self, BufRead, Write};
use std::path::Path;

use ontologic_core::{
    Error as StoreError, Store,
    backend::{Backend, NewRecord, Proposal, ProposalState},
    model::{
        Actor, Approver, Candidate, Fact, FactKey, Iri, Literal, Location, ProposalId, RecordId,
        Term,
    },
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
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(initialize_workspace(&workspace, |prompt| {
            ask_approver(prompt, &mut io::stdin().lock(), &mut io::stderr().lock())
        }))
}

enum Prompt<'a> {
    Install(&'a str),
    Recover {
        proposal: ProposalId,
        proposed_version: Option<&'a str>,
        mismatch: Option<&'a str>,
        remaining: usize,
    },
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
    let quads = parse_vocabulary(STANDARD_VOCABULARY)?;
    let version = vocabulary_version(&quads)?;
    let bundled_hash = format!("{:x}", Sha256::digest(STANDARD_VOCABULARY));
    let (store, mut approved) = if store_path.try_exists()? {
        (Store::open(&store_path)?, None)
    } else {
        let Approval::Confirm(approver) = approve(Prompt::Install(&version))? else {
            return Ok(());
        };
        std::fs::create_dir_all(&store_path)?;
        (Store::open(&store_path)?, Some(approver))
    };

    // Read and resolve pending proposals under the store lock.
    let mut pending = store
        .proposals(ProposalState::Open)
        .await
        .map_err(|error| format!("未確定の提案を読み出せませんでした。({error})"))?
        .into_iter()
        .filter(|proposal| proposal.proposed_by.as_str() == PROPOSER)
        .collect::<Vec<_>>();
    let proposer = Actor::agent(PROPOSER)?;
    if store
        .changes(None)
        .await?
        .iter()
        .any(|change| change.proposed_by.as_str() == PROPOSER)
    {
        // Also handles an interruption immediately after confirmation.
        withdraw_pending(&store, &pending, &proposer).await?;
        return Ok(());
    }
    if !pending.is_empty() {
        let mut selected = None;
        let mut first_mismatch = None;
        for (index, proposal) in pending.iter().enumerate() {
            match check_proposal(&store, proposal, &quads, &version, &bundled_hash).await {
                Ok(()) => {
                    selected = Some(index);
                    break;
                }
                Err(error)
                    if matches!(
                        error.downcast_ref::<StoreError>(),
                        Some(StoreError::Backend(_))
                    ) =>
                {
                    return Err(format!(
                        "標準語彙の提案 {} の記録または出典を読み出せませんでした。提案を保持しました。({error})",
                        proposal.id.0
                    )
                    .into());
                }
                Err(error) => {
                    if first_mismatch.is_none() {
                        first_mismatch = Some(error.to_string());
                    }
                }
            }
        }
        let approval = approve(Prompt::Recover {
            proposal: pending[selected.unwrap_or(0)].id,
            proposed_version: selected.map(|_| version.as_str()),
            mismatch: first_mismatch.as_deref().filter(|_| selected.is_none()),
            remaining: pending.len() - 1,
        })?;
        match approval {
            Approval::Defer => return Ok(()),
            Approval::Restart => {
                withdraw_pending(&store, &pending, &proposer).await?;
                approved = None;
            }
            Approval::Confirm(approver) => {
                let index =
                    selected.ok_or("同梱語彙と一致する提案を確定候補にできませんでした。")?;
                let proposal = pending.remove(index);
                let change = store
                    .confirm(proposal.id, &approver)
                    .await
                    .map_err(|error| format!("標準語彙の提案を確定できませんでした。({error})"))?;
                withdraw_pending(&store, &pending, &proposer).await?;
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
            content_hash: bundled_hash.clone(),
        })
        .await?;
    let stored = store.record(&record).await?;
    if stored.body != STANDARD_VOCABULARY || stored.content_hash != bundled_hash {
        return Err("同梱語彙の SHA-256 を持つ保存済み記録が同梱語彙と一致しません。".into());
    }
    let candidates = vocabulary_facts(&store, &record, &quads)
        .await?
        .into_iter()
        .map(Candidate::AddFact)
        .collect();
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

async fn withdraw_pending(
    store: &Store<impl Backend>,
    pending: &[Proposal],
    proposer: &Actor,
) -> Result<(), Box<dyn Error>> {
    for proposal in pending {
        store.withdraw(proposal.id, proposer).await?;
        eprintln!("標準語彙の提案 {} を取り下げました。", proposal.id.0);
    }
    Ok(())
}

async fn check_proposal(
    store: &Store<impl Backend>,
    proposal: &Proposal,
    bundled_quads: &[Quad],
    bundled_version: &str,
    bundled_hash: &str,
) -> Result<(), Box<dyn Error>> {
    let Some(Candidate::AddFact(fact)) = proposal.candidates.first() else {
        return Err("標準語彙の提案の出典を特定できません。".into());
    };
    let record_id = fact.source().record();
    let record = store.record(record_id).await?;
    let version = vocabulary_version(&parse_vocabulary(&record.body)?)?;
    let actual_hash = format!("{:x}", Sha256::digest(&record.body));
    if actual_hash != bundled_hash || record.content_hash != actual_hash {
        return Err(format!(
            "SHA-256 が一致しません。提案 v{version} の本文: {actual_hash} / 保存値: {} / 同梱 v{bundled_version}: {bundled_hash}",
            record.content_hash
        )
        .into());
    }

    let actual = proposal
        .candidates
        .iter()
        .map(|candidate| match candidate {
            Candidate::AddFact(fact) => Ok(fact.key()),
            _ => Err("標準語彙の提案に事実の追加以外の候補が含まれています。"),
        })
        .collect::<Result<HashSet<FactKey>, _>>()?;
    let expected = vocabulary_facts(store, record_id, bundled_quads)
        .await?
        .iter()
        .map(Fact::key)
        .collect::<HashSet<_>>();
    if actual != expected || actual.len() != proposal.candidates.len() {
        return Err("提案の候補集合が同梱語彙と一致しません。".into());
    }
    Ok(())
}

async fn vocabulary_facts(
    store: &Store<impl Backend>,
    record: &RecordId,
    quads: &[Quad],
) -> Result<Vec<Fact>, Box<dyn Error>> {
    let mut facts = Vec::new();
    let mut seen = HashSet::new();
    for quad in quads {
        let fact = sourced_fact(store, record, quad.clone()).await?;
        if seen.insert(fact.key()) {
            facts.push(fact);
        }
    }
    Ok(facts)
}

fn parse_vocabulary(body: &[u8]) -> Result<Vec<Quad>, oxigraph::io::RdfSyntaxError> {
    RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(body)
        .collect()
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
    Err("語彙の owl:versionInfo を特定できません。".into())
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
        Prompt::Recover {
            proposal,
            proposed_version,
            mismatch,
            remaining,
        } => {
            if let Some(version) = proposed_version {
                writeln!(
                    output,
                    "中断した標準語彙 v{version} の提案 {} を確定できます。",
                    proposal.0
                )?;
            }
            if let Some(reason) = mismatch {
                writeln!(
                    output,
                    "確定できる標準語彙の提案がありません。提案 {}: {reason}",
                    proposal.0
                )?;
            }
            let matches_bundle = proposed_version.is_some();
            if matches_bundle && remaining > 0 {
                writeln!(
                    output,
                    "この提案を確定すると、残りの標準語彙の提案を取り下げます。"
                )?;
            }
            loop {
                if matches_bundle {
                    write!(output, "この提案を確定するには y、")?;
                }
                write!(
                    output,
                    "標準語彙の提案をすべて取り下げてやり直すには r、見送るには空欄を入力してください: "
                )?;
                output.flush()?;
                let mut choice = String::new();
                input.read_line(&mut choice)?;
                match choice.trim() {
                    "" => return Ok(Approval::Defer),
                    "r" => return Ok(Approval::Restart),
                    "y" if matches_bundle => break,
                    _ => {}
                }
            }
        }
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
                            assert!(matches!(prompt, Prompt::Recover { .. }));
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
                        Prompt::Recover { .. } if restart => Ok(Approval::Restart),
                        Prompt::Recover { .. } | Prompt::Install(_) => test_approval(),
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
    fn recovery_withdraws_duplicate_proposals_and_preserves_other_actors()
    -> Result<(), Box<dyn Error>> {
        for already_confirmed in [false, true] {
            let workspace = Workspace::new()?;
            let store_path = workspace.0.join("vocabulary");
            tokio::runtime::Builder::new_current_thread()
                .build()?
                .block_on(async {
                    let failed = initialize_workspace(&workspace.0, |_| {
                        Ok(Approval::Confirm(Approver::human(Actor::human(PROPOSER)?)?))
                    })
                    .await;
                    assert!(failed.is_err());
                    let store = Store::open(&store_path)?;
                    let original = &store.proposals(ProposalState::Open).await?[0];
                    let duplicate = store
                        .propose(&Actor::agent(PROPOSER)?, original.candidates.clone())
                        .await?;
                    let unrelated = store
                        .propose(&Actor::agent("test-other")?, original.candidates.clone())
                        .await?;
                    if already_confirmed {
                        let Approval::Confirm(approver) = test_approval()? else {
                            panic!("試験用の承認者が必要です");
                        };
                        store.confirm(original.id, &approver).await?;
                    }
                    drop(store);

                    initialize_workspace(&workspace.0, |prompt| {
                        assert!(!already_confirmed);
                        assert!(matches!(prompt, Prompt::Recover { remaining: 1, .. }));
                        test_approval()
                    })
                    .await?;
                    let store = Store::open(&store_path)?;
                    let changes = store.changes(None).await?;
                    assert_eq!(changes.len(), 1);
                    assert_eq!(changes[0].proposal, original.id);
                    let open = store.proposals(ProposalState::Open).await?;
                    assert_eq!(open.len(), 1);
                    assert_eq!(open[0].id, unrelated);
                    let withdrawn = store.proposals(ProposalState::Withdrawn).await?;
                    assert_eq!(withdrawn.len(), 1);
                    assert_eq!(withdrawn[0].id, duplicate);
                    Ok::<(), Box<dyn Error>>(())
                })?;
        }
        Ok(())
    }

    #[test]
    fn recovery_displays_stored_version_and_blocks_different_hash() -> Result<(), Box<dyn Error>> {
        let workspace = Workspace::new()?;
        let store_path = workspace.0.join("vocabulary");
        std::fs::create_dir(&store_path)?;
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let old_body = format!("<{ONTOLOGY}> <{VERSION_INFO}> \"0.0.1\" .").into_bytes();
                let old_hash = format!("{:x}", Sha256::digest(&old_body));
                let bundled_hash = format!("{:x}", Sha256::digest(STANDARD_VOCABULARY));
                let store = Store::open(&store_path)?;
                let quads = parse_vocabulary(&old_body)?;
                let record = store
                    .register_record(NewRecord {
                        body: old_body,
                        origin: ORIGIN.into(),
                        content_hash: old_hash.clone(),
                    })
                    .await?;
                let mut candidates = Vec::new();
                for quad in quads {
                    candidates.push(Candidate::AddFact(
                        sourced_fact(&store, &record, quad).await?,
                    ));
                }
                let old = store.propose(&Actor::agent(PROPOSER)?, candidates).await?;
                drop(store);

                let mut output = Vec::new();
                initialize_workspace(&workspace.0, |prompt| {
                    ask_approver(prompt, &mut &b"y\n\n"[..], &mut output)
                })
                .await?;
                let message = String::from_utf8(output)?;
                assert!(message.contains("提案 v0.0.1"));
                assert!(message.contains(&old_hash));
                assert!(message.contains(&bundled_hash));
                assert!(message.contains("SHA-256 が一致しません"));
                assert!(
                    initialize_workspace(&workspace.0, |_| test_approval())
                        .await
                        .is_err()
                );

                let store = Store::open(&store_path)?;
                assert!(store.changes(None).await?.is_empty());
                assert_eq!(store.proposals(ProposalState::Open).await?[0].id, old);
                drop(store);

                initialize_workspace(&workspace.0, |prompt| match prompt {
                    Prompt::Recover { .. } => Ok(Approval::Restart),
                    Prompt::Install(_) => test_approval(),
                })
                .await?;
                let store = Store::open(&store_path)?;
                assert_eq!(store.changes(None).await?.len(), 1);
                assert_eq!(store.proposals(ProposalState::Withdrawn).await?[0].id, old);
                Ok(())
            })
    }

    #[test]
    fn recovery_selects_later_matching_proposal() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let workspace = Workspace::new()?;
                let store_path = workspace.0.join("vocabulary");
                std::fs::create_dir(&store_path)?;
                let store = Store::open(&store_path)?;
                let record = store
                    .register_record(NewRecord {
                        body: STANDARD_VOCABULARY.to_vec(),
                        origin: ORIGIN.into(),
                        content_hash: format!("{:x}", Sha256::digest(STANDARD_VOCABULARY)),
                    })
                    .await?;
                let quads = parse_vocabulary(STANDARD_VOCABULARY)?;
                let mut candidates: Vec<_> = vocabulary_facts(&store, &record, &quads)
                    .await?
                    .into_iter()
                    .map(Candidate::AddFact)
                    .collect();
                let proposer = Actor::agent(PROPOSER)?;
                let incomplete = store.propose(&proposer, candidates[1..].to_vec()).await?;
                candidates.reverse();
                let matching = store.propose(&proposer, candidates).await?;
                drop(store);

                initialize_workspace(&workspace.0, |prompt| {
                    assert!(matches!(
                        prompt,
                        Prompt::Recover { proposal, proposed_version: Some(_), mismatch: None, .. }
                            if proposal == matching
                    ));
                    ask_approver(prompt, &mut &b"y\ntest-owner\n"[..], &mut Vec::new())
                })
                .await?;
                let store = Store::open(&store_path)?;
                assert_eq!(store.changes(None).await?[0].proposal, matching);
                assert_eq!(
                    store.proposals(ProposalState::Withdrawn).await?[0].id,
                    incomplete
                );
                Ok(())
            })
    }

    #[test]
    fn recovery_keeps_proposal_open_when_record_cannot_be_read() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let workspace = Workspace::new()?;
                let store_path = workspace.0.join("vocabulary");
                std::fs::create_dir(&store_path)?;
                let store = Store::open(&store_path)?;
                let record = store
                    .register_record(NewRecord {
                        body: STANDARD_VOCABULARY.to_vec(),
                        origin: ORIGIN.into(),
                        content_hash: format!("{:x}", Sha256::digest(STANDARD_VOCABULARY)),
                    })
                    .await?;
                let quads = parse_vocabulary(STANDARD_VOCABULARY)?;
                let candidates = vocabulary_facts(&store, &record, &quads)
                    .await?
                    .into_iter()
                    .map(Candidate::AddFact)
                    .collect();
                let proposal = store.propose(&Actor::agent(PROPOSER)?, candidates).await?;
                drop(store);

                // 本文の読み出しだけを失敗させ、提案は保存したままにする。
                let body = {
                    let store = oxigraph::store::Store::open(&store_path)?;
                    let predicate = oxigraph::model::NamedNodeRef::new("urn:ontologic:p:body")?;
                    let body = store
                        .quads_for_pattern(None, Some(predicate), None, None)
                        .next()
                        .transpose()?
                        .ok_or("記録の本文がありません")?;
                    store.remove(&body)?;
                    body
                };
                let error = initialize_workspace(&workspace.0, |_| {
                    panic!("読み出しに失敗した提案の操作を求めました")
                })
                .await
                .unwrap_err();
                let message = error.to_string();
                assert!(message.contains(&format!(
                    "標準語彙の提案 {} の記録または出典を読み出せませんでした",
                    proposal.0
                )));
                assert!(!message.contains("一致しません"));

                let store = Store::open(&store_path)?;
                let open = store.proposals(ProposalState::Open).await?;
                assert_eq!(open.len(), 1);
                assert_eq!(open[0].id, proposal);
                assert!(store.proposals(ProposalState::Withdrawn).await?.is_empty());
                assert!(store.changes(None).await?.is_empty());
                drop(store);

                oxigraph::store::Store::open(&store_path)?.insert(&body)?;
                initialize_workspace(&workspace.0, |prompt| {
                    assert!(matches!(
                        prompt,
                        Prompt::Recover { proposal: id, proposed_version: Some(_), .. }
                            if id == proposal
                    ));
                    test_approval()
                })
                .await?;
                let store = Store::open(&store_path)?;
                assert_eq!(store.changes(None).await?[0].proposal, proposal);
                Ok(())
            })
    }

    #[test]
    fn recovery_offers_restart_for_unverifiable_proposals() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let no_version = format!("<{ONTOLOGY}> <urn:test:predicate> \"value\" .");
                let old_version = format!("<{ONTOLOGY}> <{VERSION_INFO}> \"0.0.1\" .");
                for (body, retract, reason) in [
                    (no_version.as_bytes(), false, "owl:versionInfo"),
                    (old_version.as_bytes(), false, "SHA-256 が一致しません"),
                    (STANDARD_VOCABULARY, true, "出典を特定できません"),
                    (
                        STANDARD_VOCABULARY,
                        false,
                        "候補集合が同梱語彙と一致しません",
                    ),
                ] {
                    let workspace = Workspace::new()?;
                    let store_path = workspace.0.join("vocabulary");
                    std::fs::create_dir(&store_path)?;
                    let store = Store::open(&store_path)?;
                    let hash = format!("{:x}", Sha256::digest(STANDARD_VOCABULARY));
                    let content_hash = if body == no_version.as_bytes() {
                        format!("{:x}", Sha256::digest(body))
                    } else {
                        hash
                    };
                    let record = store
                        .register_record(NewRecord {
                            body: body.to_vec(),
                            origin: ORIGIN.into(),
                            content_hash,
                        })
                        .await?;
                    let fact =
                        sourced_fact(&store, &record, parse_vocabulary(body)?.remove(0)).await?;
                    let candidate = if retract {
                        Candidate::Retract {
                            key: fact.key(),
                            basis: fact.source().clone(),
                        }
                    } else {
                        Candidate::AddFact(fact)
                    };
                    let bad = store
                        .propose(&Actor::agent(PROPOSER)?, vec![candidate])
                        .await?;
                    drop(store);

                    let mut output = Vec::new();
                    assert!(
                        initialize_workspace(&workspace.0, |_| test_approval())
                            .await
                            .is_err()
                    );
                    let restarted = initialize_workspace(&workspace.0, |prompt| {
                        let input: &[u8] = match prompt {
                            Prompt::Recover {
                                proposed_version: None,
                                ..
                            } => b"y\nr\n",
                            Prompt::Install(_) => b"test-owner\n",
                            _ => panic!("照合できない提案が承認候補になりました"),
                        };
                        ask_approver(prompt, &mut { input }, &mut output)
                    })
                    .await;
                    assert!(String::from_utf8(output)?.contains(reason));
                    let store = Store::open(&store_path)?;
                    assert_eq!(store.proposals(ProposalState::Withdrawn).await?[0].id, bad);
                    let changes = store.changes(None).await?;
                    if body == old_version.as_bytes() {
                        assert!(restarted.unwrap_err().to_string().contains("保存済み記録"));
                        assert!(changes.is_empty());
                    } else {
                        restarted?;
                        assert_eq!(changes.len(), 1);
                        assert_ne!(changes[0].proposal, bad);
                    }
                    assert!(store.proposals(ProposalState::Open).await?.is_empty());
                }
                Ok(())
            })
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
                let locked =
                    initialize_workspace(&parent, |_| panic!("ロック中のストアで承認を求めました"))
                        .await;
                assert!(locked.is_err());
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
