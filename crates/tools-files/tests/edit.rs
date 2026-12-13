//! `write_file`, `edit_file` and `apply_patch` as a model calls them: tolerances and their limits, several edits,
//! patches applied or refused whole, stale files, BOM and line ends.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_files::fs;
use tempfile::TempDir;

struct Workspace {
    dir: TempDir,
    registry: ToolRegistry,
}

impl Workspace {
    fn new() -> Self {
        let mut registry = ToolRegistry::new();
        fs::register_all(&mut registry).unwrap();
        Self {
            dir: tempfile::tempdir().unwrap(),
            registry,
        }
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.dir.path().join(name)).unwrap()
    }

    fn text(&self, name: &str) -> String {
        String::from_utf8(self.bytes(name)).unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        self.dir.path().join(name).exists()
    }

    /// The names in the workspace, sorted: no temporary file may be left.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    async fn call(&self, tool: &str, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(self.dir.path(), CancellationToken::new());
        self.registry.call(tool, input, &ctx).await
    }

    async fn ok(&self, tool: &str, input: Value) -> String {
        let output = self.call(tool, input).await;
        assert!(!output.is_error, "{tool}: {}", output.text_content());
        output.text_content()
    }

    async fn error(&self, tool: &str, input: Value) -> String {
        let output = self.call(tool, input).await;
        assert!(output.is_error, "{tool} should fail: {}", output.text_content());
        output.text_content()
    }

    async fn edit(&self, path: &str, old: &str, new: &str) -> ToolOutput {
        self.call("edit_file", json!({"path": path, "old_string": old, "new_string": new}))
            .await
    }
}

#[tokio::test]
async fn each_tolerance_is_used_and_said() {
    let ws = Workspace::new();
    ws.file("quotes.md", "He said \u{201C}yes\u{201D}, it\u{2019}s fine.\n");
    let quotes = ws.edit("quotes.md", "\"yes\", it's", "\"no\", it's").await;
    assert!(
        quotes
            .text_content()
            .contains("matched with straight and curly quotes taken as one")
    );
    assert_eq!(ws.text("quotes.md"), "He said \u{201C}no\u{201D}, it\u{2019}s fine.\n");

    ws.file("spaces.rs", "fn a() {  \n    one();\n}\n");
    let spaces = ws
        .edit("spaces.rs", "fn a() {\n    one();", "fn a() {\n    two();")
        .await;
    assert!(
        spaces
            .text_content()
            .contains("matched ignoring spaces at the ends of lines")
    );
    assert_eq!(ws.text("spaces.rs"), "fn a() {\n    two();\n}\n");

    ws.file("indent.py", "class A:\n    def a(self):\n        return 1\n");
    let indent = ws
        .edit(
            "indent.py",
            "def a(self):\n    return 1\n",
            "def a(self):\n    x = 2\n    return x\n",
        )
        .await;
    assert!(
        indent.text_content().contains("matched ignoring indentation"),
        "{}",
        indent.text_content()
    );
    assert_eq!(
        ws.text("indent.py"),
        "class A:\n    def a(self):\n        x = 2\n        return x\n"
    );
}

#[tokio::test]
async fn the_limits_of_tolerance_are_said_with_the_closest_lines() {
    let ws = Workspace::new();
    ws.file(
        "a.rs",
        "fn main() {\n    let total = compute(1, 2);\n    show(total);\n}\n",
    );
    let wrong = ws
        .edit("a.rs", "    let totl = compute(1, 2);\n    show(total);", "x")
        .await;
    assert!(wrong.is_error);
    let text = wrong.text_content();
    assert!(text.contains("The closest text is at lines 2-3"), "{text}");
    assert!(text.contains("the file has `let total = compute(1, 2);`"), "{text}");
    let unrelated = ws.edit("a.rs", "nothing like it", "x").await;
    assert!(
        unrelated
            .text_content()
            .ends_with("Read the file again and copy the text.")
    );
    // A match must be unique, loose ones too.
    ws.file("twice.rs", "  a(); \n    a();\t\n");
    let twice = ws.edit("twice.rs", "a();", "b();").await;
    assert!(
        twice
            .text_content()
            .starts_with("`old_string` occurs 2 times in `twice.rs` (lines 1, 2)"),
        "{}",
        twice.text_content()
    );
    let loose_twice = ws.edit("twice.rs", "a();\n", "b();\n").await;
    assert!(loose_twice.is_error, "{}", loose_twice.text_content());
    ws.file("twice.rs", "  x(); \n    x();\t\n");
    let loose = ws.edit("twice.rs", "x();\nx();", "y();").await;
    assert!(
        loose.text_content().contains("matched ignoring indentation"),
        "{}",
        loose.text_content()
    );
    assert_eq!(ws.text("twice.rs"), "  y();\n");
}

#[tokio::test]
async fn several_edits_apply_in_order_all_or_none() {
    let ws = Workspace::new();
    ws.file("a.txt", "one\ntwo\nthree\n");
    let both = ws
        .ok(
            "edit_file",
            json!({"path": "a.txt", "edits": [
                {"old_string": "one", "new_string": "ONE"},
                {"old_string": "ONE\ntwo", "new_string": "ONE\nTWO"}
            ]}),
        )
        .await;
    assert_eq!(
        both,
        "edited `a.txt`: 2 places changed\nedit 1: from line 1\nedit 2: from line 1"
    );
    assert_eq!(ws.text("a.txt"), "ONE\nTWO\nthree\n");

    let failed = ws
        .error(
            "edit_file",
            json!({"path": "a.txt", "edits": [
                {"old_string": "three", "new_string": "3"},
                {"old_string": "four", "new_string": "4"}
            ]}),
        )
        .await;
    assert!(
        failed.starts_with("edit 2 of 2: `old_string` was not found"),
        "{failed}"
    );
    assert!(failed.ends_with("Nothing was changed."));
    assert_eq!(ws.text("a.txt"), "ONE\nTWO\nthree\n");

    let both_ways = ws
        .error(
            "edit_file",
            json!({"path": "a.txt", "old_string": "a", "new_string": "b", "edits": [{"old_string": "c", "new_string": "d"}]}),
        )
        .await;
    assert!(both_ways.contains("not both"));
}

const THREE_FILES: &str = "*** Begin Patch
*** Add File: docs/new.md
+# New
+text
*** Update File: src/lib.rs
@@ fn b() {
-    old();
+    new();
*** Delete File: old.txt
*** End Patch";

#[tokio::test]
async fn a_patch_over_three_files_is_applied_whole() {
    let ws = Workspace::new();
    ws.file("src/lib.rs", "fn a() {\n    old();\n}\nfn b() {\n    old();\n}\n");
    ws.file("old.txt", "bye\n");
    let done = ws.ok("apply_patch", json!({"patch": THREE_FILES})).await;
    assert_eq!(
        done,
        "applied the patch to 3 files:\nA docs/new.md\nM src/lib.rs\nD old.txt"
    );
    assert_eq!(ws.text("docs/new.md"), "# New\ntext\n");
    assert_eq!(
        ws.text("src/lib.rs"),
        "fn a() {\n    old();\n}\nfn b() {\n    new();\n}\n"
    );
    assert!(!ws.exists("old.txt"));
    assert_eq!(ws.names(), ["docs", "src"], "no temporary file left");
}

#[tokio::test]
async fn a_patch_with_one_bad_file_changes_nothing() {
    let ws = Workspace::new();
    ws.file("src/lib.rs", "fn a() {\n    x();\n}\n");
    ws.file("old.txt", "bye\n");
    let refused = ws.error("apply_patch", json!({"patch": THREE_FILES})).await;
    assert!(
        refused.starts_with("section 1 of `src/lib.rs`: the line `fn b() {` (after @@) was not found"),
        "{refused}"
    );
    assert!(refused.ends_with("Nothing was changed."));
    assert!(!ws.exists("docs/new.md"));
    assert!(ws.exists("old.txt"));
    assert_eq!(ws.text("src/lib.rs"), "fn a() {\n    x();\n}\n");

    // A failure while writing puts back what was written: here the last file needs a directory where a file is.
    ws.file("blocker", "a file");
    let patch =
        "*** Begin Patch\n*** Update File: old.txt\n-bye\n+hello\n*** Add File: blocker/inside.txt\n+x\n*** End Patch";
    let failed = ws.error("apply_patch", json!({"patch": patch})).await;
    assert!(failed.ends_with("The files already changed were put back."), "{failed}");
    assert_eq!(ws.text("old.txt"), "bye\n");
}

#[tokio::test]
async fn a_patch_moves_a_file_and_tolerates_spacing() {
    let ws = Workspace::new();
    ws.file("a.rs", "fn a() {\n    one();   \n}\n");
    let patch = "*** Begin Patch\n*** Update File: a.rs\n*** Move to: b.rs\n fn a() {\n-    one();\n+    two();\n }\n*** End Patch";
    assert_eq!(
        ws.ok("apply_patch", json!({"patch": patch})).await,
        "applied the patch to 1 file:\nR a.rs -> b.rs"
    );
    assert!(!ws.exists("a.rs"));
    assert_eq!(ws.text("b.rs"), "fn a() {\n    two();\n}\n");
}

#[tokio::test]
async fn a_file_changed_since_it_was_read_is_not_overwritten() {
    let ws = Workspace::new();
    ws.file("a.txt", "one\n");
    ws.ok("read_file", json!({"path": "a.txt"})).await;
    // Someone else writes it.
    ws.file("a.txt", "one\ntwo\n");
    let stale = "`a.txt` changed since you last read it";
    assert!(ws.edit("a.txt", "one", "1").await.text_content().starts_with(stale));
    assert!(
        ws.error("write_file", json!({"path": "a.txt", "content": "x"}))
            .await
            .starts_with(stale)
    );
    let patch = "*** Begin Patch\n*** Update File: a.txt\n-one\n+1\n*** End Patch";
    assert!(
        ws.error("apply_patch", json!({"patch": patch}))
            .await
            .starts_with(stale)
    );
    assert_eq!(ws.text("a.txt"), "one\ntwo\n");

    // Read again, it can be changed; and a tool's own write is what the model saw.
    ws.ok("read_file", json!({"path": "a.txt"})).await;
    assert!(!ws.edit("a.txt", "one", "1").await.is_error);
    assert!(!ws.edit("a.txt", "two", "2").await.is_error, "after its own edit");
    ws.ok("write_file", json!({"path": "a.txt", "content": "fresh\n"}))
        .await;
    assert!(!ws.edit("a.txt", "fresh", "new").await.is_error, "after its own write");
    // A file never read may be changed.
    ws.file("b.txt", "b\n");
    assert!(!ws.edit("b.txt", "b", "c").await.is_error);
}

#[tokio::test]
async fn crlf_and_bom_are_kept() {
    let ws = Workspace::new();
    ws.file("win.txt", b"\xEF\xBB\xBFone\r\ntwo\r\nthree\r\n");
    assert!(!ws.edit("win.txt", "two\nthree", "2\n3").await.is_error);
    assert_eq!(ws.bytes("win.txt"), b"\xEF\xBB\xBFone\r\n2\r\n3\r\n");
    ws.ok("write_file", json!({"path": "win.txt", "content": "a\nb\n"}))
        .await;
    assert_eq!(ws.bytes("win.txt"), b"\xEF\xBB\xBFa\r\nb\r\n");
    let patch = "*** Begin Patch\n*** Update File: win.txt\n a\n-b\n+c\n*** End Patch";
    ws.ok("apply_patch", json!({"patch": patch})).await;
    assert_eq!(ws.bytes("win.txt"), b"\xEF\xBB\xBFa\r\nc\r\n");
    // A new file is written as given.
    ws.ok("write_file", json!({"path": "new.txt", "content": "x\ny\n"}))
        .await;
    assert_eq!(ws.bytes("new.txt"), b"x\ny\n");
    assert_eq!(ws.names(), ["new.txt", "win.txt"], "no temporary file left");
}

#[tokio::test]
async fn a_long_text_is_written_in_parts_with_append() {
    let ws = Workspace::new();
    // The first call creates the file, the next ones add to it.
    ws.ok(
        "write_file",
        json!({"path": "doc/report.md", "content": "# Report\n\nPart one.\n", "append": true}),
    )
    .await;
    ws.ok(
        "write_file",
        json!({"path": "doc/report.md", "content": "\n## Part two\n\nMore.\n", "append": true}),
    )
    .await;
    assert_eq!(
        ws.text("doc/report.md"),
        "# Report\n\nPart one.\n\n## Part two\n\nMore.\n"
    );
    // Without `append` the file is replaced, as before.
    ws.ok("write_file", json!({"path": "doc/report.md", "content": "new\n"}))
        .await;
    assert_eq!(ws.text("doc/report.md"), "new\n");
    // The BOM and the CRLF of an existing file stay.
    ws.file("win.txt", b"\xEF\xBB\xBFone\r\n");
    ws.ok(
        "write_file",
        json!({"path": "win.txt", "content": "two\nthree\n", "append": true}),
    )
    .await;
    assert_eq!(ws.bytes("win.txt"), b"\xEF\xBB\xBFone\r\ntwo\r\nthree\r\n");
    // A file that is not text cannot be added to.
    ws.file("data.bin", [0xFF, 0xFE, 0x00, 0x80]);
    let refused = ws
        .error(
            "write_file",
            json!({"path": "data.bin", "content": "x", "append": true}),
        )
        .await;
    assert!(refused.contains("not a text file"), "{refused}");
}
