//! A folder's changes against its last commit (25.1), on real repositories: what became of each file, the lines
//! marked, what is not compared, and that nothing a repository's configuration names is run; and what a command of a
//! turn changed (25.4).
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_agent_loop::session::SessionId;
use seshat_core_types::ErrorKind;
use seshat_host::{
    CancellationToken, ChangeKind, FileChanges, FolderChanges, Host, MarkKind, PermissionMode, RepositoryState,
    TurnEvent, TurnRequest,
};
use seshat_model_api::{ScriptedModel, Turn};

struct World {
    dir: tempfile::TempDir,
    host: Host,
}

/// Runs `git` in `folder` as a person with no setting of their own would: it must succeed.
fn git(folder: &Path, args: &[&str]) {
    let output = plain_git(folder, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn plain_git(folder: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// A repository at `folder`, its line endings left as written.
fn repository(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    git(folder, &["init", "-q", "-b", "main"]);
    git(folder, &["config", "core.autocrlf", "false"]);
}

fn write(folder: &Path, name: &str, content: impl AsRef<[u8]>) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn commit(folder: &Path) {
    git(folder, &["add", "-A"]);
    git(folder, &["commit", "-q", "-m", "c"]);
}

/// Numbered lines, `1` to `count`.
fn lines(count: u32) -> String {
    let mut text = String::new();
    for n in 1..=count {
        text.push_str("line ");
        text.push_str(&n.to_string());
        text.push('\n');
    }
    text
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        Self { dir, host }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    async fn folder(&self, folder: &Path) -> FolderChanges {
        self.host
            .folder_changes(folder, &CancellationToken::new())
            .await
            .unwrap()
    }

    async fn file(&self, folder: &Path, path: &str, from: Option<&str>) -> FileChanges {
        self.host
            .file_changes(folder, path, from, &CancellationToken::new())
            .await
            .unwrap()
    }
}

/// The list as `kind path` rows.
fn listed(changes: &FolderChanges) -> Vec<String> {
    changes
        .files
        .iter()
        .map(|change| match &change.from {
            Some(from) => format!("{:?} {} from {from}", change.kind, change.path),
            None => format!("{:?} {}", change.kind, change.path),
        })
        .collect()
}

/// The marks as `(kind, line, lines, before)`.
fn marked(changes: &FileChanges) -> Vec<(MarkKind, u64, u64, &str)> {
    changes
        .marks
        .iter()
        .map(|mark| (mark.kind, mark.line, mark.lines, mark.before.as_str()))
        .collect()
}

/// A repository with one commit, then a change of every kind.
fn changed(world: &World) -> PathBuf {
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, ".gitignore", "ignored.log\n");
    write(&repo, "kept.txt", "kept\n");
    write(&repo, "edited.txt", lines(10));
    write(&repo, "staged.txt", "before\n");
    write(&repo, "gone.txt", "it was here\n");
    write(&repo, "old name.txt", lines(20));
    write(&repo, "data.bin", [0u8, 1, 2, 3]);
    write(&repo, "unstaged then removed.txt", "x\n");
    write(&repo, "out of index.txt", "y\n");
    write(&repo, "crlf.txt", "a\r\nb\r\nc\r\n");
    write(&repo, "sub/deep.txt", "deep\n");
    commit(&repo);

    // Line 2 replaced, line 5 taken out, two lines added at the end.
    let edited = lines(10).replace("line 2\n", "line two\n").replace("line 5\n", "") + "line 11\nline 12\n";
    write(&repo, "edited.txt", edited);
    write(&repo, "staged.txt", "after\n");
    git(&repo, &["add", "staged.txt"]);
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    git(&repo, &["mv", "old name.txt", "nouveau nom é.txt"]);
    write(
        &repo,
        "nouveau nom é.txt",
        lines(20).replace("line 7\n", "line seven\n"),
    );
    write(&repo, "data.bin", [0u8, 9, 9]);
    std::fs::remove_file(repo.join("unstaged then removed.txt")).unwrap();
    git(&repo, &["rm", "-q", "--cached", "out of index.txt"]);
    write(&repo, "crlf.txt", "a\r\nB\r\nc\r\n");
    write(&repo, "sub/deep.txt", "deeper\n");
    write(&repo, "added.txt", "staged and new\n");
    git(&repo, &["add", "added.txt"]);
    write(&repo, "sub/new file ü.txt", "untracked\n");
    write(&repo, "ignored.log", "noise\n");
    repo
}

#[tokio::test]
async fn each_file_that_differs_from_the_last_commit_is_listed_with_what_became_of_it() {
    let world = World::new();
    let repo = changed(&world);
    let changes = world.folder(&repo).await;
    assert_eq!(changes.state, RepositoryState::Repository);
    assert!(!changes.truncated);
    assert_eq!(
        listed(&changes),
        [
            "New added.txt",
            "Modified crlf.txt",
            "Modified data.bin",
            "Modified edited.txt",
            "Removed gone.txt",
            "Renamed nouveau nom é.txt from old name.txt",
            "Modified out of index.txt",
            "Modified staged.txt",
            "Modified sub/deep.txt",
            "New sub/new file ü.txt",
            "Removed unstaged then removed.txt",
        ]
    );
}

#[tokio::test]
async fn a_changed_file_is_marked_where_its_lines_were_added_replaced_or_removed() {
    let world = World::new();
    let repo = changed(&world);

    let edited = world.file(&repo, "edited.txt", None).await;
    assert_eq!(edited.kind, Some(ChangeKind::Modified));
    assert_eq!(edited.before.as_deref(), Some(lines(10).as_str()));
    assert_eq!(
        marked(&edited),
        [
            (MarkKind::Replaced, 2, 1, "line 2\n"),
            (MarkKind::Removed, 4, 0, "line 5\n"),
            (MarkKind::Added, 10, 2, ""),
        ]
    );

    let staged = world.file(&repo, "staged.txt", None).await;
    assert_eq!(marked(&staged), [(MarkKind::Replaced, 1, 1, "before\n")]);

    let crlf = world.file(&repo, "crlf.txt", None).await;
    assert_eq!(marked(&crlf), [(MarkKind::Replaced, 2, 1, "b\n")]);

    let renamed = world.file(&repo, "nouveau nom é.txt", Some("old name.txt")).await;
    assert_eq!(renamed.kind, Some(ChangeKind::Renamed));
    assert_eq!(renamed.before.as_deref(), Some(lines(20).as_str()));
    assert_eq!(marked(&renamed), [(MarkKind::Replaced, 7, 1, "line 7\n")]);

    let removed = world.file(&repo, "gone.txt", None).await;
    assert_eq!(removed.kind, Some(ChangeKind::Removed));
    assert_eq!(removed.before.as_deref(), Some("it was here\n"));
    assert!(removed.marks.is_empty());

    for new in ["added.txt", "sub/new file ü.txt"] {
        let file = world.file(&repo, new, None).await;
        assert_eq!(file.kind, Some(ChangeKind::New), "{new}");
        assert!(file.before.is_none() && file.marks.is_empty(), "{new}");
    }
    for same in ["kept.txt", "ignored.log", "never.txt"] {
        let file = world.file(&repo, same, None).await;
        assert_eq!(file.kind, None, "{same}");
        assert!(file.before.is_none() && file.marks.is_empty(), "{same}");
    }

    // Taken out of the index and still there: said changed, as the list says, with nothing marked.
    let unindexed = world.file(&repo, "out of index.txt", None).await;
    assert_eq!(unindexed.kind, Some(ChangeKind::Modified));
    assert_eq!(unindexed.before.as_deref(), Some("y\n"));
    assert!(unindexed.marks.is_empty());

    let binary = world.file(&repo, "data.bin", None).await;
    assert_eq!(binary.kind, Some(ChangeKind::Modified));
    assert!(binary.binary && binary.before.is_none() && binary.marks.is_empty());
}

#[tokio::test]
async fn a_file_that_became_binary_or_is_too_big_says_so() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "was-text.txt", "text\n");
    write(&repo, "big.txt", "small\n");
    write(&repo, "shrunk.txt", "a line of a big file\n".repeat(60_000));
    write(&repo, "removed.bin", [0u8, 1, 2]);
    commit(&repo);
    write(&repo, "was-text.txt", [0u8, 1, 2]);
    write(&repo, "big.txt", "a line of a big file\n".repeat(60_000));
    write(&repo, "shrunk.txt", "small\n");
    std::fs::remove_file(repo.join("removed.bin")).unwrap();

    for name in ["was-text.txt", "removed.bin"] {
        let file = world.file(&repo, name, None).await;
        assert!(file.binary && file.before.is_none() && file.marks.is_empty(), "{name}");
    }
    for name in ["big.txt", "shrunk.txt"] {
        let file = world.file(&repo, name, None).await;
        assert_eq!(file.kind, Some(ChangeKind::Modified), "{name}");
        assert!(file.too_big && file.before.is_none() && file.marks.is_empty(), "{name}");
    }
}

#[tokio::test]
async fn a_folder_inside_a_repository_lists_its_own_files_from_itself() {
    let world = World::new();
    let repo = changed(&world);
    let sub = repo.join("sub");
    assert_eq!(
        listed(&world.folder(&sub).await),
        ["Modified deep.txt", "New new file ü.txt"]
    );
    let deep = world.file(&sub, "deep.txt", None).await;
    assert_eq!(marked(&deep), [(MarkKind::Replaced, 1, 1, "deep\n")]);
    assert_eq!(
        world.file(&sub, "new file ü.txt", None).await.kind,
        Some(ChangeKind::New)
    );
}

#[tokio::test]
async fn a_rename_staged_a_change_undone_and_a_conflict_are_said_as_against_the_commit() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "outside.txt", lines(20));
    write(&repo, "sub/first.txt", lines(30));
    write(&repo, "sub/kept.txt", "kept\n");
    commit(&repo);
    // A rename alone, which the status says by itself, from the root and from a folder inside.
    git(&repo, &["mv", "sub/first.txt", "sub/second.txt"]);
    git(&repo, &["mv", "outside.txt", "sub/come in.txt"]);
    assert_eq!(
        listed(&world.folder(&repo).await),
        [
            "Renamed sub/come in.txt from outside.txt",
            "Renamed sub/second.txt from sub/first.txt",
        ]
    );
    assert_eq!(
        listed(&world.folder(&repo.join("sub")).await),
        ["New come in.txt", "Renamed second.txt from first.txt"]
    );

    // Staged, then put back as the commit has it: nothing differs, though the status names it.
    write(&repo, "sub/kept.txt", "staged\n");
    git(&repo, &["add", "sub/kept.txt"]);
    write(&repo, "sub/kept.txt", "kept\n");
    let said = listed(&world.folder(&repo).await);
    assert!(!said.iter().any(|row| row.contains("kept")), "{said:?}");

    // A conflict is a change.
    git(&repo, &["reset", "-q", "--hard"]);
    git(&repo, &["checkout", "-q", "-b", "other"]);
    write(&repo, "sub/kept.txt", "theirs\n");
    commit(&repo);
    git(&repo, &["checkout", "-q", "main"]);
    write(&repo, "sub/kept.txt", "ours\n");
    commit(&repo);
    assert!(!plain_git(&repo, &["merge", "-q", "other"]).status.success());
    assert_eq!(listed(&world.folder(&repo).await), ["Modified sub/kept.txt"]);
    assert_eq!(listed(&world.folder(&repo.join("sub")).await), ["Modified kept.txt"]);
}

#[tokio::test]
async fn reading_a_folder_writes_nothing_in_its_repository() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "a.txt", "a\n");
    commit(&repo);
    // Another time on the same text: what a plain `git status` writes into the index.
    let file = std::fs::File::options().write(true).open(repo.join("a.txt")).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    drop(file);
    let index = repo.join(".git").join("index");
    let before = std::fs::read(&index).unwrap();
    assert!(world.folder(&repo).await.files.is_empty());
    assert_eq!(std::fs::read(&index).unwrap(), before);
    git(&repo, &["status"]);
    assert_ne!(std::fs::read(&index).unwrap(), before, "a plain git writes it");
}

#[tokio::test]
async fn before_a_first_commit_every_file_is_new() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    assert!(world.folder(&repo).await.files.is_empty());
    write(&repo, "staged.txt", "s\n");
    git(&repo, &["add", "staged.txt"]);
    write(&repo, "loose.txt", "l\n");
    // A folder new as a whole is listed file by file.
    write(&repo, "new folder/deep/inside.txt", "i\n");
    write(&repo, "dropped.txt", "d\n");
    git(&repo, &["add", "dropped.txt"]);
    std::fs::remove_file(repo.join("dropped.txt")).unwrap();
    assert_eq!(world.file(&repo, "dropped.txt", None).await.kind, None);
    assert_eq!(
        listed(&world.folder(&repo).await),
        ["New loose.txt", "New new folder/deep/inside.txt", "New staged.txt"]
    );
    for name in ["loose.txt", "staged.txt"] {
        assert_eq!(
            world.file(&repo, name, None).await.kind,
            Some(ChangeKind::New),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_folder_with_no_repository_says_so_and_a_nested_one_is_not_a_file() {
    let world = World::new();
    let plain = world.path("plain");
    write(&plain, "a.txt", "a\n");
    let changes = world.folder(&plain).await;
    assert_eq!(changes.state, RepositoryState::NoRepository);
    assert!(changes.files.is_empty());
    assert_eq!(world.file(&plain, "a.txt", None).await.kind, None);

    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "a.txt", "a\n");
    commit(&repo);
    repository(&repo.join("nested"));
    write(&repo, "nested/b.txt", "b\n");
    assert!(world.folder(&repo).await.files.is_empty());
    // Inside the repository's own folder there is no working tree.
    assert_eq!(
        world.folder(&repo.join(".git")).await.state,
        RepositoryState::NoRepository
    );
}

#[tokio::test]
async fn what_is_not_a_folder_or_a_file_of_it_is_refused() {
    let world = World::new();
    let repo = changed(&world);
    let cancel = CancellationToken::new();
    for folder in [PathBuf::from("relative"), world.path("missing"), repo.join("kept.txt")] {
        let refused = world.host.folder_changes(&folder, &cancel).await.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{folder:?}");
    }
    let sub = repo.join("sub");
    for (path, from) in [("../kept.txt", None), ("deep.txt", Some("../kept.txt")), ("", None)] {
        let refused = world.host.file_changes(&sub, path, from, &cancel).await.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{path:?} {from:?}");
    }
    // A name is a name, not a pattern.
    assert_eq!(world.file(&repo, "*.txt", None).await.kind, None);
}

#[tokio::test]
async fn a_name_that_reads_as_a_pattern_is_the_name_of_one_file() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "[x].txt", "bracketed\n");
    write(&repo, "x.txt", "plain\n");
    commit(&repo);
    write(&repo, "[x].txt", "bracketed, changed\n");
    write(&repo, "x.txt", "plain, changed\n");
    let file = world.file(&repo, "[x].txt", None).await;
    assert_eq!(marked(&file), [(MarkKind::Replaced, 1, 1, "bracketed\n")]);
}

#[tokio::test]
async fn what_commands_are_kept_out_of_is_left_out() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "private/key.txt", "the key\n");
    write(&repo, "open.txt", "o\n");
    commit(&repo);
    write(&repo, "private/key.txt", "another key\n");
    write(&repo, "private/new.txt", "n\n");
    write(&repo, "open.txt", "changed\n");
    let mut settings = world.host.sandbox_settings().unwrap();
    settings.deny_read = vec![repo.join("private")];
    world.host.set_sandbox_settings(&settings).unwrap();

    assert_eq!(listed(&world.folder(&repo).await), ["Modified open.txt"]);
    let cancel = CancellationToken::new();
    for (path, from) in [("private/key.txt", None), ("open.txt", Some("private/key.txt"))] {
        let refused = world.host.file_changes(&repo, path, from, &cancel).await.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Denied, "{path} {from:?}");
    }
    if cfg!(windows) {
        let refused = world
            .host
            .file_changes(&repo, "PRIVATE/KEY.txt", None, &cancel)
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Denied);
    }
    let refused = world
        .host
        .folder_changes(&repo.join("private"), &cancel)
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Denied);

    // The host's own secrets are never listed, whatever the person's list says.
    let data = world.path("data");
    repository(&data);
    write(&data, "secrets.json", "{}\n");
    write(&data, "other.json", "{}\n");
    let files = listed(&world.folder(&data).await);
    assert!(files.contains(&"New other.json".to_owned()), "{files:?}");
    assert!(!files.iter().any(|file| file.ends_with("secrets.json")), "{files:?}");
}

/// A setting that runs a command leaving `marks/<name>`, then `after`.
fn leaves(marks: &Path, name: &str, after: &str) -> String {
    let mark = marks.join(name).display().to_string().replace('\\', "/");
    format!("echo ran >> '{mark}'; {after}")
}

fn ran(marks: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(marks)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn forget(marks: &Path) {
    std::fs::remove_dir_all(marks).unwrap();
    std::fs::create_dir(marks).unwrap();
}

#[tokio::test]
async fn nothing_a_repositorys_configuration_names_is_run() {
    let world = World::new();
    let marks = world.path("marks");
    std::fs::create_dir(&marks).unwrap();

    // A submodule, with a filter of its own.
    let origin = world.path("origin");
    repository(&origin);
    write(&origin, ".gitattributes", "*.txt filter=inner\n");
    write(&origin, "inside.txt", "i\n");
    commit(&origin);

    let repo = world.path("repo");
    repository(&repo);
    write(
        &repo,
        ".gitattributes",
        "*.txt filter=evil diff=evil\n*.dat filter=long\n",
    );
    write(&repo, "a.txt", "one\n");
    write(&repo, "b.dat", "one\n");
    git(
        &repo,
        &["submodule", "add", "-q", &origin.display().to_string(), "module"],
    );
    commit(&repo);
    let module = repo.join("module");
    git(
        &module,
        &["config", "filter.inner.clean", &leaves(&marks, "inner", "cat")],
    );

    for (key, value) in [
        ("core.fsmonitor", leaves(&marks, "fsmonitor", "false")),
        ("diff.external", leaves(&marks, "external", "true")),
        ("diff.evil.command", leaves(&marks, "command", "true")),
        ("diff.evil.textconv", leaves(&marks, "textconv", "cat")),
        ("filter.evil.clean", leaves(&marks, "clean", "cat")),
        ("filter.evil.smudge", leaves(&marks, "smudge", "cat")),
        ("filter.evil.required", "true".to_owned()),
        ("filter.long.process", leaves(&marks, "process", "false")),
    ] {
        git(&repo, &["config", key, &value]);
    }
    // The same length, so that only reading the content can tell.
    write(&repo, "a.txt", "two\n");
    write(&repo, "b.dat", "two\n");
    write(&module, "inside.txt", "j\n");

    // The repository does run them, when asked by a plain `git`. The long-running filter, which fails, stops the
    // command that starts it, so the other commands go without it.
    let without = ["-c", "filter.long.process="];
    plain_git(&repo, &["status"]);
    for args in [
        &["status"][..],
        &["diff"],
        &["diff", "--no-ext-diff", "--textconv"],
        &["-C", "module", "diff"],
    ] {
        plain_git(&repo, &[&without[..], args].concat());
    }
    let found = ran(&marks);
    for name in ["clean", "fsmonitor", "inner", "process", "textconv"] {
        assert!(found.iter().any(|mark| mark == name), "{name} never ran: {found:?}");
    }
    assert!(
        found.iter().any(|mark| mark == "external" || mark == "command"),
        "{found:?}"
    );
    forget(&marks);

    let changes = world.folder(&repo).await;
    assert_eq!(listed(&changes), ["Modified a.txt", "Modified b.dat"]);
    for name in ["a.txt", "b.dat"] {
        let file = world.file(&repo, name, None).await;
        assert_eq!(marked(&file), [(MarkKind::Replaced, 1, 1, "one\n")], "{name}");
    }
    assert_eq!(ran(&marks), Vec::<String>::new());
}

#[tokio::test]
async fn a_repository_missing_what_it_holds_is_not_fetched_from() {
    let world = World::new();
    let marks = world.path("marks");
    std::fs::create_dir(&marks).unwrap();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "a.txt", "one\n");
    commit(&repo);
    let output = plain_git(&repo, &["rev-parse", "HEAD:a.txt"]);
    let blob = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    // As a partial clone whose remote is a program.
    let fetch = leaves(&marks, "fetch", "false").replace(' ', "% ");
    for (key, value) in [
        ("core.repositoryformatversion", "1".to_owned()),
        ("extensions.partialclone", "origin".to_owned()),
        ("remote.origin.promisor", "true".to_owned()),
        ("remote.origin.url", format!("ext::sh -c {fetch}")),
        ("protocol.ext.allow", "always".to_owned()),
    ] {
        git(&repo, &["config", key, &value]);
    }
    let object = repo.join(".git/objects").join(&blob[..2]).join(&blob[2..]);
    let mut permissions = std::fs::metadata(&object).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&object, permissions).unwrap();
    std::fs::remove_file(&object).unwrap();
    std::fs::remove_file(repo.join("a.txt")).unwrap();

    plain_git(&repo, &["show", "HEAD:a.txt"]);
    assert_eq!(ran(&marks), ["fetch"], "a plain git asks the remote");
    forget(&marks);

    assert_eq!(listed(&world.folder(&repo).await), ["Removed a.txt"]);
    let refused = world
        .host
        .file_changes(&repo, "a.txt", None, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Tool);
    assert_eq!(ran(&marks), Vec::<String>::new());
}

/// A turn in `project` whose model makes `turns`, run to its end.
async fn turn(host: &Host, project: &str, turns: Vec<Turn>) -> SessionId {
    let model = Arc::new(ScriptedModel::new(turns));
    let request = TurnRequest::new("do it")
        .in_project(project.to_owned())
        .with_mode(PermissionMode::Autonomous)
        .with_model(model);
    let mut handle = host.start_turn(request).await.unwrap();
    while let Some(event) = tokio::time::timeout(Duration::from_mins(1), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        if let TurnEvent::ToolResult {
            text, is_error: true, ..
        } = event
        {
            panic!("a call failed: {text}");
        }
    }
    handle.session
}

/// What a call changed, as `kind path` rows.
fn call(host: &Host, session: &SessionId, id: &str) -> Vec<String> {
    host.call_changes(session)
        .unwrap()
        .get(id)
        .map(|changed| {
            changed
                .files
                .iter()
                .map(|file| format!("{:?} {}", file.kind, file.path))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn what_a_command_creates_changes_and_removes_is_kept_with_its_call() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, ".gitignore", "ignored/\n");
    write(&repo, "changed.txt", "before\n");
    write(&repo, "removed.txt", "there\n");
    write(&repo, "kept.txt", "kept\n");
    commit(&repo);
    // Changed before the turn, and not by the command: the person's own.
    write(&repo, "kept.txt", "kept, edited by the person\n");
    let project = world.host.projects().add("repo", &repo).unwrap().id;
    let command = |id: &str, command: &str| Turn::tool_call(id, "bash", json!({"command": command}));
    let session = turn(
        &world.host,
        &project,
        vec![
            command(
                "one",
                "echo after > changed.txt && rm removed.txt && echo new > made.txt && mkdir ignored && echo x > ignored/y",
            ),
            command("two", "cat kept.txt"),
            command("three", "git add -A && git -c user.name=t -c user.email=t@example.com commit -q -m c"),
            command("four", "echo longer than it was >> made.txt"),
            Turn::tool_call("five", "write_file", json!({"path": "by-tool.txt", "content": "t\n"})),
            Turn::text("done"),
        ],
    )
    .await;

    assert_eq!(
        call(&world.host, &session, "one"),
        ["Modified changed.txt", "New made.txt", "Removed removed.txt"]
    );
    assert!(call(&world.host, &session, "two").is_empty(), "it only read");
    assert!(
        call(&world.host, &session, "three").is_empty(),
        "a commit changes no file"
    );
    assert_eq!(call(&world.host, &session, "four"), ["Modified made.txt"]);
    assert!(
        call(&world.host, &session, "five").is_empty(),
        "a file tool says its own file"
    );

    // Kept with the session: a host opened again says the same, until the session is deleted.
    let World { dir, host } = world;
    drop(host);
    let host = Host::open(dir.path().join("data")).unwrap();
    assert_eq!(call(&host, &session, "four"), ["Modified made.txt"]);
    assert!(host.delete_session(&session).await.unwrap());
    assert!(host.call_changes(&session).unwrap().is_empty());
}

#[tokio::test]
async fn a_folder_with_too_long_a_list_is_not_read_again_until_the_app_starts_anew() {
    let world = World::new();
    let repo = world.path("repo");
    repository(&repo);
    write(&repo, "kept.txt", "k\n");
    commit(&repo);
    // One more than is listed.
    for n in 0..=5_000 {
        std::fs::write(repo.join(format!("loose{n}.txt")), "x").unwrap();
    }
    let project = world.host.projects().add("long", &repo).unwrap().id;
    let command = |id: &str, command: &str| {
        vec![
            Turn::tool_call(id, "bash", json!({"command": command})),
            Turn::text("done"),
        ]
    };
    let session = turn(&world.host, &project, command("one", "echo new > made.txt")).await;
    assert!(call(&world.host, &session, "one").is_empty(), "nothing can be said");
    assert!(world.folder(&repo).await.truncated);

    // The list is short again: the folder is still not read, in this turn or another.
    for n in 0..=5_000 {
        std::fs::remove_file(repo.join(format!("loose{n}.txt"))).unwrap();
    }
    let session = turn(&world.host, &project, command("two", "echo new > second.txt")).await;
    assert!(call(&world.host, &session, "two").is_empty(), "it is not read again");
    // The panel still reads it.
    assert_eq!(listed(&world.folder(&repo).await), ["New made.txt", "New second.txt"]);

    let World { dir, host } = world;
    drop(host);
    let host = Host::open(dir.path().join("data")).unwrap();
    let session = turn(&host, &project, command("three", "echo new > third.txt")).await;
    assert_eq!(call(&host, &session, "three"), ["New third.txt"]);
}

#[tokio::test]
async fn a_folder_with_no_repository_has_no_commands_changes() {
    let world = World::new();
    let plain = world.path("plain");
    std::fs::create_dir(&plain).unwrap();
    let project = world.host.projects().add("plain", &plain).unwrap().id;
    let session = turn(
        &world.host,
        &project,
        vec![
            Turn::tool_call("one", "bash", json!({"command": "echo new > made.txt"})),
            Turn::text("done"),
        ],
    )
    .await;
    assert!(plain.join("made.txt").is_file());
    assert!(world.host.call_changes(&session).unwrap().is_empty());
}
