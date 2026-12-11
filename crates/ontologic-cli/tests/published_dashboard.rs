use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use ontologic_core::{Store, backend::NewRecord, record_readers::ReaderError};
use serde_json::Value;

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn view(&self, args: &[&str]) -> std::io::Result<Output> {
        Command::new(env!("CARGO_BIN_EXE_ontologic"))
            .current_dir(&self.0)
            .arg("view")
            .args(args)
            .output()
    }
}

#[test]
fn view_show_reads_published_records_and_rejects_other_records() -> Result<(), ReaderError> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = std::env::temp_dir().join(format!("ontologic-view-{}-{nonce}", std::process::id()));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);

    let missing = workspace.view(&["show", &"a".repeat(64)])?;
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("語彙ストアが見つかりません"));

    fs::create_dir(workspace.0.join(".ontologic"))?;
    let (text_id, json_id, old_id) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            let store = Store::open(workspace.0.join(".ontologic/vocabulary"))?;
            let text = store
                .register_record(NewRecord {
                    body: b"meeting notes".to_vec(),
                    origin: "meeting.txt".into(),
                    content_hash: "text".into(),
                })
                .await?;
            let json = store
                .register_record(NewRecord {
                    body: br#"{"format":"another-format"}"#.to_vec(),
                    origin: "meeting.json".into(),
                    content_hash: "json".into(),
                })
                .await?;
            let old = store
                .register_record(NewRecord {
                    body: br#"{"format":"ontologic.dashboard/v1","definition_version":"sha256:old","vocabulary_version":0,"dashboard":{}}"#.to_vec(),
                    origin: "urn:ontologic:published-dashboard:old".into(),
                    content_hash: "old".into(),
                })
                .await?;
            Ok::<_, ReaderError>((text, json, old))
        })?;

    for id in [text_id, json_id] {
        let output = workspace.view(&["show", id.as_str()])?;
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("発行した断面の記録ではありません"));
        assert!(error.contains(id.as_str()));
    }

    let old = workspace.view(&["show", old_id.as_str()])?;
    assert!(
        old.status.success(),
        "{}",
        String::from_utf8_lossy(&old.stderr)
    );
    let snapshot: Value = serde_json::from_slice(&old.stdout)?;
    assert_eq!(snapshot["definition_version"], "sha256:old");

    let published = workspace.view(&["publish"])?;
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );
    let published: Value = serde_json::from_slice(&published.stdout)?;
    let id = published["id"]
        .as_str()
        .ok_or("発行した記録の ID がありません")?;
    let shown = workspace.view(&["show", id])?;
    assert!(
        shown.status.success(),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    let snapshot: Value = serde_json::from_slice(&shown.stdout)?;
    assert_eq!(snapshot["format"], "ontologic.dashboard/v1");
    assert_eq!(snapshot["definition_version"], "1");
    assert_eq!(snapshot["vocabulary_version"], 0);
    Ok(())
}
