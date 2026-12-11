use ontologic_core::{
    Store,
    backend::{Backend, NewRecord},
    model::RecordId,
    record_readers::ReaderError,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::dashboard;

const FORMAT: &str = "ontologic.dashboard/v1";

pub(crate) async fn run(args: &[String]) -> Result<(Value, bool), ReaderError> {
    let id = match args {
        [command] if command == "publish" => None,
        [command, id] if command == "show" => Some(RecordId::new(id)?),
        _ => return Err("ontologic view publish\nontologic view show <record-id>".into()),
    };
    let path = std::env::current_dir()?.join(".ontologic/vocabulary");
    if !path.try_exists()? {
        return Err(format!("語彙ストアが見つかりません ({})", path.display()).into());
    }
    let store = Store::open(path)?;
    if let Some(id) = id {
        let record = store.record(&id).await?;
        let snapshot: Value = serde_json::from_slice(&record.body)?;
        if snapshot["format"] != FORMAT {
            return Err(format!("発行した断面の記録ではありません ({})", id.as_str()).into());
        }
        return Ok((snapshot, true));
    }
    let id = publish_dashboard(&store).await?;
    Ok((json!({ "id": id.as_str() }), true))
}

async fn publish_dashboard<B: Backend>(store: &Store<B>) -> Result<RecordId, ReaderError> {
    let data = dashboard::generate(store).await?;
    let definition_version = format!(
        "sha256:{:x}",
        Sha256::digest(include_bytes!("dashboard.rs"))
    );
    let snapshot = json!({
        "format": FORMAT,
        "vocabulary_version": data["version"],
        "definition_version": definition_version,
        "dashboard": data,
    });
    let body = serde_json::to_vec(&snapshot)?;
    let content_hash = format!("{:x}", Sha256::digest(&body));
    Ok(store
        .register_record(NewRecord {
            body,
            origin: format!("urn:ontologic:published-dashboard:{content_hash}"),
            content_hash,
        })
        .await?)
}

#[cfg(test)]
mod tests {
    use ontologic_core::model::{Actor, Approver, Candidate, Fact, Iri, Location, Term};

    use super::*;

    #[test]
    fn published_dashboard_survives_a_vocabulary_change() -> Result<(), ReaderError> {
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::in_memory()?;
                let original = store
                    .register_record(NewRecord {
                        body: b"Meeting participant".to_vec(),
                        origin: "meeting.txt".into(),
                        content_hash: "meeting".into(),
                    })
                    .await?;
                let old_id = publish_dashboard(&store).await?;
                let old_body = store.record(&old_id).await?.body;
                assert_eq!(publish_dashboard(&store).await?, old_id);
                let source = store.source(&original, Location::new("L1")?).await?;
                let fact = Fact::new(
                    Iri::new("urn:test:participant")?,
                    Iri::new("http://www.w3.org/1999/02/22-rdf-syntax-ns#type")?,
                    Term::Iri(Iri::new("https://vocab.u-biosis.com/ontologic/pm#Person")?),
                    source,
                );
                let proposal = store
                    .propose(&Actor::agent("extractor")?, vec![Candidate::AddFact(fact)])
                    .await?;
                store
                    .confirm(proposal, &Approver::human(Actor::human("reviewer")?)?)
                    .await?;

                let old: Value = serde_json::from_slice(&store.record(&old_id).await?.body)?;
                let new_id = publish_dashboard(&store).await?;
                let new: Value = serde_json::from_slice(&store.record(&new_id).await?.body)?;
                assert_ne!(old_id, new_id);
                assert_eq!(store.record(&old_id).await?.body, old_body);
                assert_eq!(old["vocabulary_version"], 0);
                assert_eq!(new["vocabulary_version"], 1);
                assert_eq!(old["definition_version"], new["definition_version"]);
                assert_eq!(old["dashboard"]["types"], json!([]));
                assert_eq!(
                    new["dashboard"]["types"][0]["members"][0]["sources"][0],
                    json!({"record": original.as_str(), "location": "L1"})
                );
                Ok(())
            })
    }
}
