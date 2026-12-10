use std::fs;
use std::path::PathBuf;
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
        let output = Command::new(env!("CARGO_BIN_EXE_ontologic"))
            .current_dir(&self.0)
            .arg("record")
            .args(args)
            .output()?;
        assert_eq!(
            output.status.success(),
            complete,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(serde_json::from_slice(&output.stdout)?)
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
    assert_eq!(workspace.run(&["list", "state"], true)?, first["records"]);
    fs::remove_dir_all(input)?;

    let results = workspace.run(&["search", "state", "needle"], true)?;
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
