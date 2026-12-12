use std::collections::{BTreeMap, BTreeSet};

use ontologic_core::{
    Error, Store,
    backend::{Backend, ConflictStatus, FactQuery, ProposalState},
    model::{Basis, Candidate, Iri, Literal, Source, Term},
};
use serde_json::{Value, json};

const DCTERMS_DATE: &str = "http://purl.org/dc/terms/date";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

const PM_ISSUE: &str = "https://vocab.u-biosis.com/ontologic/pm#Issue";
const PM_DECISION: &str = "https://vocab.u-biosis.com/ontologic/pm#Decision";
const PM_ACTION_ITEM: &str = "https://vocab.u-biosis.com/ontologic/pm#ActionItem";

pub(crate) fn empty() -> Value {
    json!({"version": null, "types": [], "proposals": [], "problems": [], "work_items": [], "decisions": []})
}

pub(crate) async fn generate<B: Backend>(store: &Store<B>) -> Result<Value, Error> {
    let version = store.version().await?;
    let query = FactQuery {
        predicate: Some(Iri::new(RDF_TYPE)?),
        ..FactQuery::default()
    };
    let mut types = BTreeMap::<String, BTreeMap<String, BTreeSet<(&str, &str)>>>::new();
    let facts = store.facts(&query, Some(version)).await?;
    for row in &facts {
        let fact = &row.fact;
        if let Term::Iri(class) = fact.object() {
            types
                .entry(class.as_str().into())
                .or_default()
                .entry(fact.subject().as_str().into())
                .or_default()
                .insert(source_key(fact.source()));
        }
    }
    let mut work_items = Vec::new();
    for (class, kind) in [(PM_ISSUE, "課題"), (PM_ACTION_ITEM, "宿題")] {
        if let Some(members) = types.get(class) {
            for (id, sources) in members {
                let query = FactQuery {
                    subject: Some(Iri::new(id.as_str())?),
                    ..FactQuery::default()
                };
                let fields = store.facts(&query, Some(version)).await?;
                let mut title = BTreeMap::new();
                let mut assignee = BTreeMap::new();
                let mut due = BTreeMap::new();
                for row in &fields {
                    let fact = &row.fact;
                    let target = match fact.predicate().as_str() {
                        "http://www.w3.org/2000/01/rdf-schema#label"
                        | "urn:ontologic:property:title" => &mut title,
                        "https://vocab.u-biosis.com/ontologic/pm#assignedTo"
                        | "urn:ontologic:property:assignee" => &mut assignee,
                        "urn:ontologic:property:due" => &mut due,
                        _ => continue,
                    };
                    let value = field_value(fact.object());
                    target
                        .entry(value)
                        .or_insert_with(BTreeSet::new)
                        .insert(source_key(fact.source()));
                }
                work_items.push(json!({
                    "id": id,
                    "kind": kind,
                    "sources": source_json(sources.clone()),
                    "title": field_json(title),
                    "assignee": field_json(assignee),
                    "due": field_json(due),
                }));
            }
        }
    }
    let mut decisions = Vec::new();
    if let Some(members) = types.get(PM_DECISION) {
        for (id, sources) in members {
            let query = FactQuery {
                subject: Some(Iri::new(id.as_str())?),
                ..FactQuery::default()
            };
            let fields = store.facts(&query, Some(version)).await?;
            let mut title = BTreeMap::new();
            let mut decided_by = BTreeMap::new();
            let mut date = BTreeMap::new();
            for row in &fields {
                let fact = &row.fact;
                let target = match fact.predicate().as_str() {
                    "http://www.w3.org/2000/01/rdf-schema#label" => &mut title,
                    "https://vocab.u-biosis.com/ontologic/pm#decidedBy" => &mut decided_by,
                    DCTERMS_DATE => &mut date,
                    _ => continue,
                };
                target
                    .entry(field_value(fact.object()))
                    .or_insert_with(BTreeSet::new)
                    .insert(source_key(fact.source()));
            }
            decisions.push(json!({
                "id": id,
                "sources": source_json(sources.clone()),
                "title": field_json(title),
                "decided_by": field_json(decided_by),
                "date": field_json(date),
            }));
        }
    }
    let types: Vec<_> = types
        .into_iter()
        .map(|(class, members)| {
            let count = members.len();
            let members: Vec<_> = members
                .into_iter()
                .map(|(id, sources)| json!({"id": id, "sources": source_json(sources)}))
                .collect();
            json!({"class": class, "count": count, "members": members})
        })
        .collect();
    let proposals: Vec<_> = store
        .proposals(ProposalState::Open)
        .await?
        .iter()
        .map(|proposal| item_json(proposal.id.0, &proposal.candidates, &[]))
        .collect();
    let problems: Vec<_> = store
        .conflicts(ConflictStatus::Open)
        .await?
        .iter()
        .map(|conflict| item_json(conflict.id.0, &conflict.candidates, &conflict.basis))
        .collect();

    Ok(
        json!({"version": version.0, "types": types, "proposals": proposals, "problems": problems, "work_items": work_items, "decisions": decisions}),
    )
}

fn field_value(term: &Term) -> &str {
    match term {
        Term::Iri(iri) => iri.as_str(),
        Term::Literal(
            Literal::Plain(value) | Literal::Lang { value, .. } | Literal::Typed { value, .. },
        ) => value,
        Term::NoRecord => "記録なし",
    }
}

fn field_json(values: BTreeMap<&str, BTreeSet<(&str, &str)>>) -> Vec<Value> {
    values
        .into_iter()
        .map(|(value, sources)| json!({"id": value, "sources": source_json(sources)}))
        .collect()
}

fn item_json(id: u64, candidates: &[Candidate], basis: &[Basis]) -> Value {
    let mut sources: BTreeSet<_> = basis.iter().filter_map(basis_source).collect();
    for candidate in candidates {
        match candidate {
            Candidate::AddFact(fact) => {
                sources.insert(source_key(fact.source()));
            }
            Candidate::Retract { key, basis } => {
                sources.extend([source_key(key.fact().source()), source_key(basis)]);
            }
            Candidate::ChangeType(change) => {
                sources.extend(change.add.iter().map(|fact| source_key(fact.source())));
                sources.extend(
                    change
                        .retract
                        .iter()
                        .map(|key| source_key(key.fact().source())),
                );
                sources.insert(source_key(&change.basis));
            }
            Candidate::ClaimIdentity { basis, .. } | Candidate::RevokeIdentity { basis, .. } => {
                sources.extend(basis_source(basis));
            }
            Candidate::Split(split) => {
                sources.extend(basis_source(&split.basis));
                sources.extend(
                    split
                        .parts
                        .iter()
                        .flat_map(|part| &part.facts)
                        .map(|key| source_key(key.fact().source())),
                );
            }
            Candidate::SplitType(split) => {
                sources.extend(basis_source(&split.basis));
                sources.extend(
                    split
                        .parts
                        .iter()
                        .flat_map(|part| &part.facts)
                        .map(|key| source_key(key.fact().source())),
                );
            }
        }
    }
    json!({"id": id, "sources": source_json(sources)})
}

fn basis_source(basis: &Basis) -> Option<(&str, &str)> {
    match basis {
        Basis::Source(source) => Some(source_key(source)),
        Basis::Statement(_) => None,
    }
}

fn source_key(source: &Source) -> (&str, &str) {
    (source.record().as_str(), source.location().as_str())
}

fn source_json(sources: BTreeSet<(&str, &str)>) -> Vec<Value> {
    sources
        .into_iter()
        .map(|(record, location)| json!({"record": record, "location": location}))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{error::Error, time::Instant};

    use ontologic_core::{
        backend::{ConflictKind, ConflictTarget, NewConflict, NewRecord},
        model::{
            Actor, Approver, Fact, IndividualId, LinkId, Location, Namespace, TypeChange, TypeId,
        },
    };

    use super::*;

    #[test]
    fn work_items_show_confirmed_fields_and_sources() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::in_memory()?;
                let proposer = Actor::agent("test-extractor")?;
                let approver = Approver::human(Actor::human("test-reviewer")?)?;
                let record = store
                    .register_record(NewRecord {
                        body: b"Submit the report".to_vec(),
                        origin: "work-items.txt".into(),
                        content_hash: "work-items".into(),
                    })
                    .await?;
                let subject = Iri::new("urn:test:submit")?;
                let mut candidates = Vec::new();
                for (predicate, object, location) in [
                    (RDF_TYPE, Term::Iri(Iri::new(PM_ACTION_ITEM)?), "line:1"),
                    (
                        "http://www.w3.org/2000/01/rdf-schema#label",
                        Term::Literal(Literal::Plain("Submit the report".into())),
                        "line:1",
                    ),
                    (
                        "https://vocab.u-biosis.com/ontologic/pm#assignedTo",
                        Term::Iri(Iri::new("urn:test:reviewer")?),
                        "line:2",
                    ),
                    (
                        "urn:ontologic:property:due",
                        Term::Literal(Literal::Plain("2027-01-15".into())),
                        "line:3",
                    ),
                ] {
                    let source = store.source(&record, Location::new(location)?).await?;
                    candidates.push(Candidate::AddFact(Fact::new(
                        subject.clone(),
                        Iri::new(predicate)?,
                        object,
                        source,
                    )));
                }
                let proposal = store.propose(&proposer, candidates).await?;
                assert_eq!(generate(&store).await?["work_items"], json!([]));
                store.confirm(proposal, &approver).await?;
                let dashboard = generate(&store).await?;
                let item = &dashboard["work_items"][0];
                assert_eq!(item["kind"], "宿題");
                assert_eq!(item["title"][0]["id"], "Submit the report");
                assert_eq!(item["assignee"][0]["id"], "urn:test:reviewer");
                assert_eq!(item["due"][0]["id"], "2027-01-15");
                assert_eq!(item["due"][0]["sources"][0]["record"], record.as_str());
                assert_eq!(item["due"][0]["sources"][0]["location"], "line:3");
                Ok(())
            })
    }

    #[test]
    fn issues_show_multiple_current_fields() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
            let store = Store::in_memory()?;
            let proposer = Actor::agent("test-extractor")?;
            let approver = Approver::human(Actor::human("test-reviewer")?)?;
            let record = store.register_record(NewRecord {
                body: b"Issue with two titles and two assignees".to_vec(),
                origin: "issue.txt".into(),
                content_hash: "issue-fixture".into(),
            }).await?;
            let subject = Iri::new("urn:test:issue")?;
            let mut facts = Vec::new();
            for (line, (predicate, object)) in [
                (RDF_TYPE, Term::Iri(Iri::new(PM_ISSUE)?)),
                ("urn:ontologic:property:title", Term::Literal(Literal::Plain("First title".into()))),
                ("urn:ontologic:property:title", Term::Literal(Literal::Plain("Second title".into()))),
                ("urn:ontologic:property:assignee", Term::Literal(Literal::Plain("Alice".into()))),
                ("urn:ontologic:property:assignee", Term::Literal(Literal::Plain("Bob".into()))),
            ].into_iter().enumerate() {
                let source = store.source(&record, Location::new(format!("line:{}", line + 1))?).await?;
                facts.push(Fact::new(subject.clone(), Iri::new(predicate)?, object, source));
            }
            let proposal = store.propose(&proposer, facts.iter().cloned().map(Candidate::AddFact).collect()).await?;
            store.confirm(proposal, &approver).await?;

            let field = |id, line| json!({"id": id, "sources": [{"record": record.as_str(), "location": line}]});
            let data = generate(&store).await?;
            let issue = &data["work_items"][0];
            assert_eq!(issue["kind"], "課題");
            assert_eq!(issue["title"], json!([field("First title", "line:2"), field("Second title", "line:3")]));
            assert_eq!(issue["assignee"], json!([field("Alice", "line:4"), field("Bob", "line:5")]));

            let basis = store.source(&record, Location::new("line:6")?).await?;
            let retraction = store.propose(&proposer, vec![Candidate::Retract {
                key: facts[1].key(), basis
            }]).await?;
            store.confirm(retraction, &approver).await?;
            assert_eq!(generate(&store).await?["work_items"][0]["title"], json!([field("Second title", "line:3")]));
            Ok(())
        })
    }

    #[test]
    fn decisions_show_confirmed_fields_and_sources() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::in_memory()?;
                let proposer = Actor::agent("test-extractor")?;
                let approver = Approver::human(Actor::human("test-reviewer")?)?;
                let record = store
                    .register_record(NewRecord {
                        body: b"Adopt the schedule\nReviewer: test-reviewer\nDate: 2026-12-11"
                            .to_vec(),
                        origin: "decisions.txt".into(),
                        content_hash: "decisions".into(),
                    })
                    .await?;
                let subject = Iri::new("urn:test:schedule")?;
                let mut candidates = Vec::new();
                for (predicate, object, location) in [
                    (RDF_TYPE, Term::Iri(Iri::new(PM_DECISION)?), "line:1"),
                    (
                        "http://www.w3.org/2000/01/rdf-schema#label",
                        Term::Literal(Literal::Plain("Adopt the schedule".into())),
                        "line:1",
                    ),
                    (
                        "https://vocab.u-biosis.com/ontologic/pm#decidedBy",
                        Term::Iri(Iri::new("urn:test:reviewer")?),
                        "line:2",
                    ),
                    (
                        DCTERMS_DATE,
                        Term::Literal(Literal::Plain("2026-12-11".into())),
                        "line:3",
                    ),
                ] {
                    let source = store.source(&record, Location::new(location)?).await?;
                    candidates.push(Candidate::AddFact(Fact::new(
                        subject.clone(),
                        Iri::new(predicate)?,
                        object,
                        source,
                    )));
                }
                let proposal = store.propose(&proposer, candidates).await?;
                assert_eq!(generate(&store).await?["decisions"], json!([]));
                store.confirm(proposal, &approver).await?;
                let dashboard = generate(&store).await?;
                let item = &dashboard["decisions"][0];
                assert_eq!(item["title"][0]["id"], "Adopt the schedule");
                assert_eq!(item["date"][0]["id"], "2026-12-11");
                assert_eq!(
                    item["date"][0]["sources"][0],
                    json!({"record": record.as_str(), "location": "line:3"})
                );
                assert_eq!(item["decided_by"][0]["id"], "urn:test:reviewer");
                assert_eq!(item["sources"][0]["record"], record.as_str());
                assert_eq!(item["decided_by"][0]["sources"][0]["location"], "line:2");
                Ok(())
            })
    }

    #[test]
    fn problems_show_sources_from_candidates_and_conflict_basis() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::in_memory()?;
                let record = store
                    .register_record(NewRecord {
                        body: b"Synthetic conflict fixture".to_vec(),
                        origin: "conflict.txt".into(),
                        content_hash: "conflict-fixture".into(),
                    })
                    .await?;
                let mut sources = Vec::new();
                for line in 1..=8 {
                    sources.push(
                        store
                            .source(&record, Location::new(format!("line:{line}"))?)
                            .await?,
                    );
                }
                let type_id = TypeId::new("task")?;
                let predicate = Iri::new("urn:test:label")?;
                let fact = |value: &str, source: &Source| {
                    Fact::new(
                        type_id.iri(),
                        predicate.clone(),
                        Term::Literal(Literal::Plain(value.into())),
                        source.clone(),
                    )
                };
                let namespace = Namespace::new("fixture")?;
                let a = IndividualId::new(namespace.clone(), "a")?;
                let b = IndividualId::new(namespace, "b")?;
                let candidates = vec![
                    Candidate::Retract {
                        key: fact("old", &sources[0]).key(),
                        basis: sources[1].clone(),
                    },
                    Candidate::ChangeType(TypeChange {
                        type_id: type_id.clone(),
                        add: vec![fact("new type", &sources[2])],
                        retract: vec![fact("old type", &sources[3]).key()],
                        basis: sources[4].clone(),
                    }),
                    Candidate::ClaimIdentity {
                        a,
                        b,
                        basis: Basis::Source(sources[5].clone()),
                    },
                    Candidate::RevokeIdentity {
                        link: LinkId(1),
                        basis: Basis::Source(sources[6].clone()),
                    },
                ];
                let conflict = store
                    .open_conflict(NewConflict {
                        target: ConflictTarget::Type(type_id.iri()),
                        kind: ConflictKind::TypeMismatch,
                        candidates,
                        basis: vec![Basis::Source(sources[7].clone())],
                    })
                    .await?;
                let expected: Vec<_> = (1..=8)
                .map(|line| json!({"record": record.as_str(), "location": format!("line:{line}")}))
                .collect();
                assert_eq!(
                    generate(&store).await?["problems"],
                    json!([{"id": conflict.0, "sources": expected}])
                );
                Ok(())
            })
    }

    #[test]
    fn measure_dashboard() -> Result<(), Box<dyn Error>> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::in_memory()?;
                let proposer = Actor::agent("test-extractor")?;
                let approver = Approver::human(Actor::human("test-reviewer")?)?;
                let record = store
                    .register_record(NewRecord {
                        body: b"Synthetic dashboard fixture".to_vec(),
                        origin: "dashboard-fixture.txt".into(),
                        content_hash: "dashboard-fixture".into(),
                    })
                    .await?;
                let source = store.source(&record, Location::new("line:1")?).await?;
                let second_source = store.source(&record, Location::new("line:2")?).await?;
                let class = Term::Iri(Iri::new(PM_ACTION_ITEM)?);
                let predicate = Iri::new(RDF_TYPE)?;
                let candidate = |i, source| {
                    Ok::<_, ontologic_core::model::ModelError>(Candidate::AddFact(Fact::new(
                        Iri::new(format!("urn:test:task:{i}"))?,
                        predicate.clone(),
                        class.clone(),
                        source,
                    )))
                };
                let count = 1_000;
                let mut facts = (0..count)
                    .map(|i| candidate(i, source.clone()))
                    .collect::<Result<Vec<_>, _>>()?;
                facts.push(candidate(0, second_source)?);
                let proposal = store.propose(&proposer, facts).await?;
                assert_eq!(generate(&store).await?["proposals"][0]["id"], proposal.0);
                assert_eq!(generate(&store).await?["types"], json!([]));
                store.confirm(proposal, &approver).await?;

                let start = Instant::now();
                let dashboard = generate(&store).await?;
                let payload = serde_json::to_vec(&dashboard)?;
                let elapsed = start.elapsed();
                assert_eq!(dashboard["types"][0]["count"], count);
                assert_eq!(dashboard["work_items"].as_array().map(Vec::len), Some(count));
                assert_eq!(dashboard["types"][0]["members"][0]["sources"][1]["location"], "line:2");
                assert_eq!(dashboard["types"][0]["members"][0]["sources"][0]["record"], record.as_str());
                assert_eq!(dashboard["proposals"], json!([]));
                println!(
                    "dashboard: {count} individuals, {} type facts, {} bytes JSON, {:.3} ms generation + encoding",
                    count + 1,
                    payload.len(),
                    elapsed.as_secs_f64() * 1_000.0,
                );
                Ok(())
            })
    }
}
