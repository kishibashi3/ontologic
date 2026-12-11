use std::collections::{BTreeMap, BTreeSet};

use ontologic_core::{
    Error, Store,
    backend::{Backend, ConflictStatus, FactQuery, ProposalState},
    model::{Basis, Candidate, Iri, Source, Term},
};
use serde_json::{Value, json};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

pub(crate) fn empty() -> Value {
    json!({"version": null, "types": [], "proposals": [], "problems": []})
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

    Ok(json!({"version": version.0, "types": types, "proposals": proposals, "problems": problems}))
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
        backend::NewRecord,
        model::{Actor, Approver, Fact, Location},
    };

    use super::*;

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
                let class = Term::Iri(Iri::new("urn:test:Task")?);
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
