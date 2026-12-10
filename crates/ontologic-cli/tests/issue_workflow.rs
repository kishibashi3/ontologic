use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn run(&self, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let output = Command::new(env!("CARGO_BIN_EXE_ontologic"))
            .current_dir(&self.0)
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    }
}

#[test]
fn issue_workflow_persists_across_cli_processes() -> Result<(), Box<dyn Error>> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = std::env::temp_dir().join(format!("ontologic-cli-{}-{nonce}", std::process::id()));
    fs::create_dir(&path)?;
    let workspace = Workspace(path);
    fs::write(
        workspace.0.join("meeting.txt"),
        "会議\n課題: 校正\n担当: 担当A\n",
    )?;
    let expected = "1-2\t課題: 校正\t[record 1, line 2]\n1-2\t担当: 担当A\t[record 1, line 3]\n";
    assert_eq!(workspace.run(&["ingest", "meeting.txt"])?, "record 1\n");
    assert_eq!(workspace.run(&["proposals"])?, expected);
    assert_eq!(workspace.run(&["issues"])?, "");
    let confirmation = workspace.run(&["confirm", "1-2", "--by", "reviewer"])?;
    assert!(confirmation.starts_with("confirmed 1-2 version 1 by reviewer at "));
    assert_eq!(workspace.run(&["proposals"])?, "");
    let issues = workspace.run(&["issues"])?;
    assert_eq!(issues, expected);
    assert_eq!(workspace.run(&["issues"])?, issues);
    Ok(())
}
