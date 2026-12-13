//! Folders kept out of reach (a sandbox's `deny_read`): every file tool refuses or hides them, the rest stays usable.
#![cfg(feature = "search")]
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_files::fs::{self, FileStates, Grep};
use tempfile::TempDir;

const REFUSED: &str = "is in a folder kept out of reach";

struct Workspace {
    dir: TempDir,
    registry: ToolRegistry,
}

impl Workspace {
    /// A workspace with `notes.txt`, `src/main.rs` and `secrets/key.txt`, its file tools kept out of `denied`.
    fn new(denied: impl FnOnce(&Path) -> Vec<PathBuf>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("notes.txt", "a public note\n"),
            ("src/main.rs", "fn main() {}\n"),
            ("secrets/key.txt", "TOKEN=hunter2\n"),
        ] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let states = FileStates::default().denying(denied(dir.path()));
        let mut registry = ToolRegistry::new();
        fs::register_all_with(&mut registry, &states).unwrap();
        registry.register_typed(Grep::default().with_states(states)).unwrap();
        Self { dir, registry }
    }

    async fn call(&self, tool: &str, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(self.dir.path(), CancellationToken::new());
        self.registry.call(tool, input, &ctx).await
    }

    async fn refused(&self, tool: &str, input: Value) {
        let output = self.call(tool, input.clone()).await;
        assert!(
            output.is_error && output.text_content().contains(REFUSED),
            "{tool} {input}: {}",
            output.text_content()
        );
    }

    async fn ok(&self, tool: &str, input: Value) -> String {
        let output = self.call(tool, input.clone()).await;
        assert!(!output.is_error, "{tool} {input}: {}", output.text_content());
        output.text_content()
    }

    fn text(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(name)).ok()
    }
}

#[tokio::test]
async fn the_tools_that_read_or_write_refuse_a_denied_folder() {
    let ws = Workspace::new(|_| vec![PathBuf::from("secrets")]);
    ws.refused("read_file", json!({"path": "secrets/key.txt"})).await;
    ws.refused("read_file", json!({"path": "./src/../secrets/key.txt"}))
        .await;
    ws.refused("write_file", json!({"path": "secrets/new.txt", "content": "x"}))
        .await;
    ws.refused(
        "edit_file",
        json!({"path": "secrets/key.txt", "old_string": "hunter2", "new_string": "x"}),
    )
    .await;
    let update = "*** Begin Patch\n*** Update File: secrets/key.txt\n-TOKEN=hunter2\n+TOKEN=x\n*** End Patch";
    ws.refused("apply_patch", json!({"patch": update})).await;
    let move_in = "*** Begin Patch\n*** Update File: notes.txt\n*** Move to: secrets/notes.txt\n-a public note\n+moved\n*** End Patch";
    ws.refused("apply_patch", json!({"patch": move_in})).await;
    assert_eq!(ws.text("secrets/key.txt").as_deref(), Some("TOKEN=hunter2\n"));
    assert!(ws.text("secrets/new.txt").is_none());
    assert_eq!(ws.text("notes.txt").as_deref(), Some("a public note\n"));

    // The rest stays usable.
    assert!(
        ws.ok("read_file", json!({"path": "notes.txt"}))
            .await
            .contains("a public note")
    );
    ws.ok(
        "edit_file",
        json!({"path": "notes.txt", "old_string": "public", "new_string": "shared"}),
    )
    .await;
}

#[tokio::test]
async fn the_tools_that_walk_leave_a_denied_folder_out() {
    let ws = Workspace::new(|_| vec![PathBuf::from("secrets")]);
    let listed = ws.ok("list_dir", json!({})).await;
    assert!(listed.contains("notes.txt") && listed.contains("src/"), "{listed}");
    assert!(!listed.contains("secrets"), "{listed}");
    ws.refused("list_dir", json!({"path": "secrets"})).await;

    let globbed = ws.ok("glob", json!({"pattern": "**/*.txt"})).await;
    assert_eq!(globbed, "notes.txt");
    ws.refused("glob", json!({"pattern": "*", "path": "secrets"})).await;

    let searched = ws.call("grep", json!({"pattern": "TOKEN|note"})).await.text_content();
    assert!(
        searched.contains("notes.txt:1:") && !searched.contains("hunter2"),
        "{searched}"
    );
    ws.refused("grep", json!({"pattern": "TOKEN", "path": "secrets/key.txt"}))
        .await;
}

#[tokio::test]
async fn an_absolute_entry_and_a_link_into_the_folder_are_refused_too() {
    let ws = Workspace::new(|dir| vec![dir.join("secrets")]);
    ws.refused("read_file", json!({"path": "secrets/key.txt"})).await;
    let door = ws.dir.path().join("door");
    if link_dir(&ws.dir.path().join("secrets"), &door) {
        ws.refused("read_file", json!({"path": "door/key.txt"})).await;
        let listed = ws.ok("list_dir", json!({})).await;
        assert!(
            listed.contains("door@"),
            "the link itself shows, not what is behind it: {listed}"
        );
        let searched = ws.call("grep", json!({"pattern": "TOKEN"})).await.text_content();
        assert!(!searched.contains("hunter2"), "{searched}");
    }
    // Nothing denied: everything is reachable, as before.
    let open = Workspace::new(|_| Vec::new());
    assert!(
        open.ok("read_file", json!({"path": "secrets/key.txt"}))
            .await
            .contains("hunter2")
    );
}

/// Makes `link` point to the directory `target`. On Windows a junction, which needs no privilege.
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|output| output.status.success())
    }
}
