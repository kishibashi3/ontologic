use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use ontologic_core::{Store, model::RecordId, record_readers::ReaderError};
use serde_json::Value;

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn run(&self, args: &[&str], complete: bool) -> Result<Value, ReaderError> {
        let output = self.output(args)?;
        assert_eq!(
            output.status.success(),
            complete,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    fn output(&self, args: &[&str]) -> std::io::Result<std::process::Output> {
        Command::new(env!("CARGO_BIN_EXE_ontologic"))
            .current_dir(&self.0)
            .arg("record")
            .args(args)
            .output()
    }
}

#[test]
fn records_are_searchable_after_reopening_originals_and_index() -> Result<(), ReaderError> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path =
        std::env::temp_dir().join(format!("ontologic-records-{}-{nonce}", std::process::id()));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);
    let input = workspace.0.join("input");
    fs::create_dir_all(input.join("nested"))?;
    let original = b"Header\nText needle\nBefore\0After NUL\n";
    fs::write(input.join("example.txt"), original)?;
    fs::write(
        input.join("nested/example.MD"),
        "# 議事録\nMarkdown needle\n",
    )?;
    fs::write(
        input.join("example.pdf"),
        include_bytes!("fixtures/records/example.pdf"),
    )?;
    fs::write(
        input.join("example.xlsx"),
        include_bytes!("fixtures/records/example.xlsx"),
    )?;
    fs::write(input.join("broken.pdf"), b"invalid PDF")?;
    fs::write(input.join("ignored.bin"), b"needle")?;

    let first = workspace.run(&["ingest", "state", "input"], false)?;
    assert_eq!(first["records"].as_array().map(Vec::len), Some(4));
    assert_eq!(first["failures"].as_array().map(Vec::len), Some(1));
    fs::remove_file(input.join("broken.pdf"))?;
    workspace.run(&["ingest", "state", "input"], true)?;
    let listed = workspace.run(&["list", "state"], true)?;
    let listed = listed.as_array().ok_or("記録が配列ではありません")?;
    let imported = first["records"]
        .as_array()
        .ok_or("記録が配列ではありません")?;
    assert_eq!(listed.len(), imported.len());
    for (record, imported) in listed.iter().zip(imported) {
        assert_eq!(record["id"], imported["id"]);
        assert_eq!(record["origin"], imported["origin"]);
        assert_eq!(record["version"], "現行");
    }
    fs::remove_dir_all(input)?;

    let output = workspace.output(&["search", "state", "needle"])?;
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let results: Value = serde_json::from_slice(&output.stdout)?;
    let hits = results.as_array().ok_or("検索結果が配列ではありません")?;
    let locations: Vec<_> = hits.iter().map(|hit| hit["location"].as_str()).collect();
    assert_eq!(
        locations,
        [Some("p.2"), Some("L2"), Some("'Example'!R3C4"), Some("L2")]
    );
    assert_eq!(
        workspace.run(&["search", "state", "議事録"], true)?[0]["location"],
        "L1"
    );
    assert_eq!(
        workspace.run(&["search", "state", "議"], true)?[0]["location"],
        "L1"
    );

    assert_eq!(
        workspace.run(&["search", "state", "After NUL"], true)?[0]["location"],
        "L3"
    );

    let id = hits[1]["id"].as_str().ok_or("記録 ID がありません")?;
    let source = workspace.run(&["source", "state", id, "L2"], true)?;
    assert_eq!(source["text"], serde_json::json!(["Text needle"]));
    let store = Store::open(workspace.0.join("state/vocabulary"))?;
    let id = RecordId::new(id)?;
    let record = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(store.record(&id))?;
    assert_eq!(record.body, original);
    Ok(())
}

#[test]
fn rebuild_recovers_all_paths_and_locations_from_the_store() -> Result<(), ReaderError> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = std::env::temp_dir().join(format!(
        "ontologic-record-rebuild-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);
    let input = workspace.0.join("input");
    fs::create_dir_all(input.join("nested"))?;
    let original = b"Title\noriginal needle\n";
    fs::write(input.join("first.txt"), original)?;
    fs::write(input.join("nested/alias.md"), original)?;
    fs::write(
        input.join("example.pdf"),
        include_bytes!("fixtures/records/example.pdf"),
    )?;
    fs::write(
        input.join("example.xlsx"),
        include_bytes!("fixtures/records/example.xlsx"),
    )?;
    let first = workspace.run(&["ingest", "state", "input"], true)?;
    let records = first["records"]
        .as_array()
        .ok_or("記録が配列ではありません")?;
    let id_at = |path: &str| {
        records
            .iter()
            .find(|record| {
                record["origin"]
                    .as_str()
                    .is_some_and(|origin| Path::new(origin).ends_with(path))
            })
            .and_then(|record| record["id"].as_str())
            .ok_or("指定したパスの記録 ID がありません")
    };
    let id = id_at("input/first.txt")?;
    assert_eq!(id, id_at("input/nested/alias.md")?);

    fs::write(input.join("first.txt"), b"new needle\n")?;
    workspace.run(&["ingest", "state", "input"], true)?;
    let list = workspace.run(&["list", "state"], true)?;
    assert_eq!(list.as_array().map(Vec::len), Some(4));
    let all = workspace.run(&["list", "state", "--include-history"], true)?;
    assert_eq!(all.as_array().map(Vec::len), Some(5));
    let versions_for_first = |records: &Value| -> Result<Vec<(String, String)>, ReaderError> {
        let mut versions: Vec<_> = records
            .as_array()
            .ok_or("記録が配列ではありません")?
            .iter()
            .filter(|record| {
                record["origin"]
                    .as_str()
                    .is_some_and(|origin| Path::new(origin).ends_with("input/first.txt"))
            })
            .map(|record| {
                Ok((
                    record["id"]
                        .as_str()
                        .ok_or("記録 ID がありません")?
                        .to_owned(),
                    record["version"]
                        .as_str()
                        .ok_or("版の状態がありません")?
                        .to_owned(),
                ))
            })
            .collect::<Result<_, ReaderError>>()?;
        versions.sort();
        Ok(versions)
    };
    let current = versions_for_first(&list)?;
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].1, "現行");
    assert_ne!(current[0].0, id);
    let mut versions = vec![current[0].clone(), (id.to_owned(), "旧版".to_owned())];
    versions.sort();
    assert_eq!(versions_for_first(&all)?, versions);

    let hits = workspace.run(&["search", "state", "needle"], true)?;
    assert_eq!(hits.as_array().map(Vec::len), Some(4));
    assert_eq!(versions_for_first(&hits)?, current);
    let all_hits = workspace.run(&["search", "state", "needle", "--include-history"], true)?;
    assert_eq!(versions_for_first(&all_hits)?, versions);
    assert_eq!(all_hits.as_array().map(Vec::len), Some(5));

    // 同じ原文が別のパスでは現行版であり続ける。
    let original_hits = workspace.run(&["search", "state", "original"], true)?;
    assert_eq!(original_hits.as_array().map(Vec::len), Some(1));
    assert_eq!(original_hits[0]["id"], id);
    assert_eq!(original_hits[0]["version"], "現行");
    let source = workspace.run(&["source", "state", id, "L2"], true)?;
    assert_eq!(source["text"], serde_json::json!(["original needle"]));

    // 同じ内容に戻した取り込みは、既存 ID をそのパスの現行版に戻す。
    fs::write(input.join("first.txt"), original)?;
    workspace.run(&["ingest", "state", "input"], true)?;
    assert_eq!(
        versions_for_first(&workspace.run(&["list", "state"], true)?)?,
        vec![(id.to_owned(), "現行".to_owned())]
    );
    fs::write(input.join("first.txt"), b"new needle\n")?;
    workspace.run(&["ingest", "state", "input"], true)?;

    fs::remove_dir_all(input)?;
    fs::remove_file(workspace.0.join("state/records.sqlite3"))?;
    for _ in 0..2 {
        let rebuilt = workspace.run(&["rebuild", "state"], true)?;
        assert_eq!(rebuilt["records"], 5);
        assert_eq!(workspace.run(&["list", "state"], true)?, list);
        assert_eq!(workspace.run(&["search", "state", "needle"], true)?, hits);
        assert_eq!(
            workspace.run(&["list", "state", "--include-history"], true)?,
            all
        );
        assert_eq!(
            workspace.run(&["search", "state", "needle", "--include-history"], true)?,
            all_hits
        );
        assert_eq!(workspace.run(&["source", "state", id, "L2"], true)?, source);
    }
    Ok(())
}

#[test]
fn legacy_versions_are_listed_and_searchable_as_unknown() -> Result<(), ReaderError> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path =
        std::env::temp_dir().join(format!("ontologic-records-{}-{nonce}", std::process::id()));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);
    let input = workspace.0.join("input");
    fs::create_dir(&input)?;
    let document = input.join("legacy.txt");
    fs::write(&document, "first needle")?;
    let first = workspace.run(&["ingest", "state", "input"], true)?;
    fs::write(&document, "second needle")?;
    let second = workspace.run(&["ingest", "state", "input"], true)?;

    // 版の管理を導入する前の索引には、現行版の対応表とビューがない。
    rusqlite::Connection::open(workspace.0.join("state/records.sqlite3"))?
        .execute_batch("DROP VIEW record_versions; DROP TABLE current_records;")?;

    let listed = workspace.run(&["list", "state"], true)?;
    let hits = workspace.run(&["search", "state", "needle"], true)?;
    for result in [&listed, &hits] {
        let records = result.as_array().ok_or("結果が配列ではありません")?;
        assert_eq!(records.len(), 2);
        for imported in [&first, &second] {
            assert!(records.iter().any(|record| {
                record["id"] == imported["records"][0]["id"] && record["version"] == "不明"
            }));
        }
    }
    assert_eq!(
        workspace.run(&["list", "state", "--include-history"], true)?,
        listed
    );
    assert_eq!(
        workspace.run(&["search", "state", "needle", "--include-history"], true)?,
        hits
    );
    Ok(())
}

#[test]
fn rebuild_lists_legacy_records_without_a_current_path_as_unknown() -> Result<(), ReaderError> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = std::env::temp_dir().join(format!(
        "ontologic-legacy-rebuild-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);
    let input = workspace.0.join("input");
    fs::create_dir(&input)?;
    let document = input.join("legacy.txt");
    fs::write(&document, "first needle")?;
    let first = workspace.run(&["ingest", "state", "input"], true)?;
    fs::write(&document, "second needle")?;
    let second = workspace.run(&["ingest", "state", "input"], true)?;

    // 旧ストアの形式を再現するため、原文と出所を残して現行版の対応を除く。
    {
        let store = oxigraph::store::Store::open(workspace.0.join("state/vocabulary"))?;
        // この IRI は oxigraph_backend.rs の pred("current-record") が生成する。
        let predicate = oxigraph::model::NamedNodeRef::new("urn:ontologic:p:current-record")?;
        let pointers = store
            .quads_for_pattern(None, Some(predicate), None, None)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(pointers.len(), 1);
        store.remove(&pointers[0])?;
    }
    fs::remove_dir_all(input)?;
    fs::remove_file(workspace.0.join("state/records.sqlite3"))?;

    assert_eq!(workspace.run(&["rebuild", "state"], true)?["records"], 2);
    for result in [
        workspace.run(&["list", "state"], true)?,
        workspace.run(&["search", "state", "needle"], true)?,
    ] {
        let records = result.as_array().ok_or("結果が配列ではありません")?;
        assert_eq!(records.len(), 2);
        for imported in [&first, &second] {
            assert!(records.iter().any(|record| {
                record["id"] == imported["records"][0]["id"] && record["version"] == "不明"
            }));
        }
    }
    Ok(())
}

#[test]
fn rebuild_recovers_original_after_index_write_fails() -> Result<(), ReaderError> {
    use sha2::{Digest, Sha256};

    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = std::env::temp_dir().join(format!(
        "ontologic-index-failure-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);
    let input = workspace.0.join("input");
    fs::create_dir(&input)?;
    let document = input.join("record.txt");
    fs::write(&document, "previous needle")?;
    let first = workspace.run(&["ingest", "state", "input"], true)?;
    let sqlite = rusqlite::Connection::open(workspace.0.join("state/records.sqlite3"))?;
    // 原文の登録と索引本文の挿入の後、現行版の更新で失敗させる。
    sqlite.execute_batch(
        "CREATE TRIGGER fail_current_record BEFORE INSERT ON current_records
         BEGIN SELECT RAISE(ABORT, 'test index write failure'); END;",
    )?;

    let original = b"updated needle";
    fs::write(&document, original)?;
    let failed = workspace.run(&["ingest", "state", "input"], false)?;
    assert_eq!(failed["records"], serde_json::json!([]));
    assert_eq!(failed["failures"].as_array().map(Vec::len), Some(1));
    assert!(
        failed["failures"][0]
            .to_string()
            .contains("test index write failure")
    );
    let output = workspace.output(&["search", "state", "needle", "--include-history"])?;
    assert!(output.status.success());
    assert!(std::str::from_utf8(&output.stderr)?.contains("索引 1 件、ストア 2 件"));
    let stale: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(stale.as_array().map(Vec::len), Some(1));
    assert_eq!(stale[0]["id"], first["records"][0]["id"]);
    assert_eq!(stale[0]["version"], "現行");

    let id = RecordId::new(format!("{:x}", Sha256::digest(original)))?;
    {
        let store = Store::open(workspace.0.join("state/vocabulary"))?;
        let record = tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(store.record(&id))?;
        assert_eq!(record.body, original);
    }
    sqlite.execute_batch("DROP TRIGGER fail_current_record;")?;
    drop(sqlite);
    fs::remove_dir_all(input)?;

    assert_eq!(workspace.run(&["rebuild", "state"], true)?["records"], 2);
    let output = workspace.output(&["search", "state", "updated needle"])?;
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let current: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(current.as_array().map(Vec::len), Some(1));
    assert_eq!(current[0]["id"], id.as_str());
    assert_eq!(current[0]["version"], "現行");
    let previous = workspace.run(
        &["search", "state", "previous needle", "--include-history"],
        true,
    )?;
    assert_eq!(previous.as_array().map(Vec::len), Some(1));
    assert_eq!(previous[0]["id"], first["records"][0]["id"]);
    assert_eq!(previous[0]["version"], "旧版");
    Ok(())
}
