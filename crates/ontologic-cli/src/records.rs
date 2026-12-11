use std::fs;
use std::path::Path;

use ontologic_core::{
    Store,
    model::{Location, RecordId},
    record_readers::{ReaderError, RecordReaders},
    records::{IndexedRecord, RecordIndex, RecordSearchResult, RecordVersion},
};
use serde_json::{Value, json};

pub(crate) async fn run(args: &[String]) -> Result<(Value, bool), ReaderError> {
    let (command, state, extra) = match args {
        [command, state, extra @ ..] => (command.as_str(), Path::new(state), extra),
        _ => return Err(usage().into()),
    };
    let index_path = state.join("records.sqlite3");
    let store_path = state.join("vocabulary");
    let (extra, include_history) = match (command, extra) {
        ("list", [flag]) | ("search", [_, flag]) if flag == "--include-history" => {
            (&extra[..extra.len() - 1], true)
        }
        _ => (extra, false),
    };
    match (command, extra) {
        ("ingest", [directory]) => {
            fs::create_dir_all(state)?;
            let store = Store::open(store_path)?;
            let mut index = RecordIndex::open(index_path)?;
            let report = index
                .ingest(&store, Path::new(directory), &RecordReaders::default())
                .await?;
            let records: Vec<_> = report.records.iter().map(record_json).collect();
            let failures: Vec<_> = report.failures.iter().map(|(path, error)| {
                json!({"path": path.to_string_lossy(), "error": error.to_string()})
            }).collect();
            Ok((
                json!({"records": records, "failures": failures}),
                failures.is_empty(),
            ))
        }
        ("rebuild", []) => {
            if !store_path.is_dir() {
                return Err(
                    format!("語彙ストアが見つかりません ({})", store_path.display()).into(),
                );
            }
            let store = Store::open(store_path)?;
            let mut index = RecordIndex::open(index_path)?;
            index.rebuild(&store, &RecordReaders::default()).await?;
            Ok((json!({"records": index.list_versions(true)?.len()}), true))
        }
        ("list", []) => {
            let index = existing_index(&index_path)?;
            let records: Vec<_> = index
                .list_versions(include_history)?
                .iter()
                .map(|record| {
                    json!({
                        "id": record.id.as_str(),
                        "origin": record.origin,
                        "version": version_label(record.version),
                    })
                })
                .collect();
            Ok((json!(records), true))
        }
        ("search", [query]) => {
            if !store_path.is_dir() {
                return Err(
                    format!("語彙ストアが見つかりません ({})", store_path.display()).into(),
                );
            }
            let store = Store::open(store_path)?;
            let result = search(&index_path, &store, query, include_history).await?;
            if result.stale {
                eprintln!(
                    "検索索引が最新の記録に追いついていません（索引 {} 件、ストア {} 件。記録と出所の組）。record rebuild で再構築してください。",
                    result.indexed_origins, result.store_origins
                );
            }
            Ok((json!(hits_json(result)), true))
        }
        ("source", [id, location]) => {
            let index = existing_index(&index_path)?;
            let store = Store::open(store_path)?;
            let source = store
                .source(&RecordId::new(id)?, Location::new(location)?)
                .await?;
            let record = store.record(source.record()).await?;
            Ok((
                json!({
                    "id": source.record().as_str(),
                    "origin": record.origin,
                    "location": source.location().as_str(),
                    "text": index.text_at(&source)?,
                }),
                true,
            ))
        }
        _ => Err(usage().into()),
    }
}

pub(crate) async fn search(
    index_path: &Path,
    store: &Store<impl ontologic_core::backend::Backend>,
    query: &str,
    include_history: bool,
) -> Result<RecordSearchResult, ReaderError> {
    let mut index = if index_path.try_exists()? {
        RecordIndex::open(index_path)?
    } else {
        RecordIndex::open(":memory:")?
    };
    index
        .search_with_freshness(store, &RecordReaders::default(), query, include_history)
        .await
}

pub(crate) fn hits_json(result: RecordSearchResult) -> Vec<Value> {
    result
        .hits
        .into_iter()
        .map(|hit| {
            json!({
                "id": hit.record.id.as_str(),
                "origin": hit.record.origin,
                "version": version_label(hit.record.version),
                "location": hit.part.location.as_str(),
                "text": hit.part.text,
            })
        })
        .collect()
}

fn existing_index(path: &Path) -> Result<RecordIndex, ReaderError> {
    if !path.is_file() {
        return Err(format!("記録の索引が見つかりません ({})", path.display()).into());
    }
    Ok(RecordIndex::open(path)?)
}

fn record_json(record: &IndexedRecord) -> Value {
    json!({"id": record.id.as_str(), "origin": record.origin})
}

fn version_label(version: RecordVersion) -> &'static str {
    match version {
        RecordVersion::Current => "現行",
        RecordVersion::Previous => "旧版",
        RecordVersion::Unknown => "不明",
    }
}

fn usage() -> &'static str {
    "ontologic record ingest <state-dir> <directory>\n\
     ontologic record rebuild <state-dir>\n\
     ontologic record list <state-dir> [--include-history]\n\
     ontologic record search <state-dir> <text> [--include-history]\n\
     ontologic record source <state-dir> <id> <location>"
}
