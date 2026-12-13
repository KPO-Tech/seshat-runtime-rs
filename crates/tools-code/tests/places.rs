//! Places outside the working directory (23.4): the file tools ask for them, what is granted is shared and given to the
//! commands as folders they may write.

// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_code::git::Git;
use seshat_tools_files::fs::{self, Access, FileStates, Grep, Needed};
use seshat_tools_process::process::{ExecFuture, Executor, Outcome, ProcessCommand, ProcessOutput, Writable};
use seshat_tools_process::shell::{Bash, Shell};
use tempfile::TempDir;

/// A person who grants everything for the session, or nothing, and keeps what they were asked.
struct Person {
    grants: bool,
    asked: Mutex<Vec<Vec<Needed>>>,
    /// The files the tools said they wrote, with what each holds.
    told: Mutex<Vec<(PathBuf, Option<String>)>>,
}

impl Person {
    fn new(grants: bool) -> Arc<Self> {
        Arc::new(Self {
            grants,
            asked: Mutex::default(),
            told: Mutex::default(),
        })
    }

    fn asked(&self) -> Vec<Vec<Needed>> {
        self.asked.lock().unwrap().clone()
    }
}

impl Access for Person {
    fn ask<'a>(
        &'a self,
        files: &'a FileStates,
        needed: &'a [Needed],
        _ctx: &'a ToolContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(needed.to_vec());
            if !self.grants {
                return Err("denied by the person".to_owned());
            }
            for place in needed {
                files.grant(&place.path, place.write, true)?;
            }
            Ok(())
        })
    }

    fn wrote(&self, path: &Path, content: Option<&[u8]>) {
        let content = content.map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        self.told.lock().unwrap().push((path.to_path_buf(), content));
    }
}

/// `work` (the working directory) beside `other` and `secrets`, with the file tools of `states`.
struct World {
    dir: TempDir,
    states: FileStates,
    registry: ToolRegistry,
}

impl World {
    fn new(person: &Arc<Person>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("work/own.txt", "mine\n"),
            ("other/notes.txt", "outside\n"),
            ("other/more.txt", "more\n"),
            ("secrets/key.txt", "TOKEN\n"),
        ] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let states = FileStates::default()
            .denying(vec![dir.path().join("secrets")])
            .with_access(Arc::clone(person) as _);
        let mut registry = ToolRegistry::new();
        fs::register_all_with(&mut registry, &states).unwrap();
        registry
            .register_typed(Grep::default().with_states(states.clone()))
            .unwrap();
        Self { dir, states, registry }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    /// `name` of the world, as it really is.
    fn real(&self, name: &str) -> PathBuf {
        std::fs::canonicalize(self.dir.path().join(name)).unwrap()
    }

    async fn call(&self, tool: &str, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(self.work(), CancellationToken::new());
        self.registry.call(tool, input, &ctx).await
    }

    async fn ok(&self, tool: &str, input: Value) -> String {
        let output = self.call(tool, input.clone()).await;
        assert!(!output.is_error, "{tool} {input}: {}", output.text_content());
        output.text_content()
    }
}

#[tokio::test]
async fn a_file_tool_asks_for_the_exact_place_it_needs_and_only_outside_the_working_directory() {
    let person = Person::new(true);
    let world = World::new(&person);
    world.ok("read_file", json!({"path": "own.txt"})).await;
    world.ok("list_dir", json!({})).await;
    assert!(person.asked().is_empty(), "nothing is asked inside");

    let notes = world.real("other/notes.txt");
    let text = world.ok("read_file", json!({"path": notes})).await;
    assert!(text.contains("outside"), "{text}");
    assert_eq!(
        person.asked(),
        [vec![Needed {
            path: notes.clone(),
            write: false
        }]]
    );
    // Granted: not asked again.
    world.ok("read_file", json!({"path": notes})).await;
    assert_eq!(person.asked().len(), 1);

    // Writing it is another question, and so is a file that is not there: for the nearest folder that is.
    world
        .ok(
            "edit_file",
            json!({"path": notes, "old_string": "outside", "new_string": "changed"}),
        )
        .await;
    assert_eq!(
        person.asked()[1],
        [Needed {
            path: notes,
            write: true
        }]
    );
    let other = world.real("other");
    world
        .ok(
            "write_file",
            json!({"path": other.join("new/deep.txt"), "content": "x"}),
        )
        .await;
    assert_eq!(
        person.asked()[2],
        [Needed {
            path: other,
            write: true
        }]
    );
    assert!(world.dir.path().join("other/new/deep.txt").is_file());
}

#[tokio::test]
async fn a_patch_asks_once_for_all_it_changes_and_a_refusal_changes_nothing() {
    let person = Person::new(false);
    let world = World::new(&person);
    let (notes, more) = (world.real("other/notes.txt"), world.real("other/more.txt"));
    let patch = format!(
        "*** Begin Patch\n*** Update File: {}\n@@\n-outside\n+in\n*** Delete File: {}\n*** End Patch\n",
        notes.display(),
        more.display()
    );
    let refused = world.call("apply_patch", json!({"patch": patch})).await;
    assert!(
        refused.is_error && refused.text_content().contains("denied by the person"),
        "{}",
        refused.text_content()
    );
    assert_eq!(
        person.asked(),
        [vec![
            Needed {
                path: notes.clone(),
                write: true
            },
            Needed {
                path: more.clone(),
                write: true
            }
        ]]
    );
    assert_eq!(std::fs::read_to_string(notes).unwrap(), "outside\n");
    assert!(more.is_file());
    for (tool, input) in [
        ("glob", json!({"pattern": "*", "path": world.real("other")})),
        ("grep", json!({"pattern": "x", "path": world.real("other")})),
    ] {
        let before = person.asked().len();
        assert!(world.call(tool, input).await.is_error);
        assert_eq!(person.asked().len(), before + 1, "{tool} asks");
    }
}

#[tokio::test]
async fn what_can_never_be_granted_is_refused_without_a_question() {
    let person = Person::new(true);
    let world = World::new(&person);
    let secret = world.real("secrets/key.txt");
    let refused = world.call("read_file", json!({"path": secret})).await;
    assert!(refused.is_error, "{}", refused.text_content());
    // A folder that holds one.
    let all = world.real(".");
    let refused = world.call("list_dir", json!({"path": all})).await;
    assert!(
        refused.is_error && refused.text_content().contains("cannot be granted"),
        "{}",
        refused.text_content()
    );
    assert!(person.asked().is_empty(), "{:?}", person.asked());

    // A drive, the person's profile and what holds it.
    let profile = world.real("other");
    let states = FileStates::default().never_whole([profile.clone()]);
    for wide in [profile.as_path(), profile.parent().unwrap()] {
        let refused = states.grant(wide, false, true).unwrap_err();
        assert!(refused.contains("too wide"), "{refused}");
    }
    let drive = profile.ancestors().last().unwrap();
    assert!(FileStates::default().grantable(drive).unwrap_err().contains("too wide"));
    assert!(states.grant(&profile.join("notes.txt"), false, true).is_ok());
}

#[test]
fn grants_are_shared_never_narrowed_and_only_folders_are_given_to_commands() {
    let person = Person::new(true);
    let world = World::new(&person);
    let (other, notes) = (world.real("other"), world.real("other/notes.txt"));
    let step = FileStates::default().sharing_grants(&world.states);
    step.grant(&other, true, true).unwrap();
    step.grant(&notes, true, true).unwrap();
    // Asked again for reading and for the turn: what was held stays.
    step.grant(&other, false, false).unwrap();
    assert!(world.states.allows(&notes, true));
    world.states.end_turn();
    assert!(world.states.allows(&other, true));

    let folders = world.states.writable_folders();
    assert_eq!(folders.len(), 1, "the file is the file tools' alone: {folders:?}");
    assert!(!folders[0].to_string_lossy().starts_with(r"\\?\"), "{folders:?}");
    assert_eq!(std::fs::canonicalize(&folders[0]).unwrap(), other);
}

/// Keeps the folders each command could write, and succeeds.
#[derive(Default)]
struct Commands(Mutex<Vec<Vec<PathBuf>>>);

impl Executor for Commands {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, _cancel: &'a CancellationToken) -> ExecFuture<'a> {
        self.0.lock().unwrap().push(command.writable_folders().to_vec());
        Box::pin(async {
            Ok(ProcessOutput::new(
                Outcome::Exited { code: Some(0) },
                String::new(),
                String::new(),
            ))
        })
    }
}

#[tokio::test]
async fn the_shell_and_git_give_each_command_the_folders_allowed_when_it_starts() {
    let allowed: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let writable = {
        let allowed = Arc::clone(&allowed);
        Writable::new(move || allowed.lock().unwrap().clone())
    };
    let ran = Arc::new(Commands::default());
    let bash = Bash::new(Shell::posix("sh"))
        .with_executor(Arc::clone(&ran) as _)
        .with_writable(writable.clone())
        .with_note("Ask before writing elsewhere.");
    let git = Git::new().with_executor(Arc::clone(&ran) as _).with_writable(writable);
    let mut registry = ToolRegistry::new();
    registry.register_typed(bash).unwrap();
    for tool in git.tools() {
        registry.register(tool).unwrap();
    }
    assert!(
        registry
            .get("bash")
            .unwrap()
            .spec()
            .description
            .ends_with("Ask before writing elsewhere.")
    );
    let ctx = ToolContext::new(Path::new("."), CancellationToken::new());
    registry.call("bash", json!({"command": "true"}), &ctx).await;
    allowed.lock().unwrap().push(PathBuf::from("/granted"));
    registry.call("bash", json!({"command": "true"}), &ctx).await;
    registry.call("git_status", json!({}), &ctx).await;
    let ran = ran.0.lock().unwrap();
    assert_eq!(ran[0], Vec::<PathBuf>::new());
    assert!(ran.len() >= 3);
    assert!(ran[1..].iter().all(|folders| folders == &[PathBuf::from("/granted")]));
}

/// The file tools of `world`'s states, guarding, asking `person`.
fn guarding(world: &World, person: &Arc<Person>) -> (FileStates, ToolRegistry) {
    let states = world.states.clone().with_access(Arc::clone(person) as _).guarding();
    let mut registry = ToolRegistry::new();
    fs::register_all_with(&mut registry, &states).unwrap();
    (states, registry)
}

#[tokio::test]
async fn a_file_that_runs_later_is_not_written_without_the_person() {
    let person = Person::new(true);
    let world = World::new(&person);
    std::fs::create_dir_all(world.work().join(".git/hooks")).unwrap();
    std::fs::write(world.work().join(".git/config"), "[core]\n").unwrap();
    // Not guarding: written as any file of the working directory.
    world
        .ok("write_file", json!({"path": "SESHAT.md", "content": "one"}))
        .await;
    assert!(person.asked().is_empty());

    let ctx = ToolContext::new(world.work(), CancellationToken::new());
    let work = world.real("work");

    // Refused: nothing is written, whether the file is there or not.
    let nobody = Person::new(false);
    let (_, registry) = guarding(&world, &nobody);
    for (tool, input) in [
        ("write_file", json!({"path": ".git/hooks/pre-commit", "content": "x"})),
        (
            "edit_file",
            json!({"path": ".git/config", "old_string": "core", "new_string": "other"}),
        ),
        (
            "apply_patch",
            json!({"patch": "*** Begin Patch\n*** Delete File: SESHAT.md\n*** End Patch\n"}),
        ),
    ] {
        let output = registry.call(tool, input, &ctx).await;
        assert!(
            output.is_error && output.text_content().contains("denied by the person"),
            "{tool}: {}",
            output.text_content()
        );
    }
    assert!(!work.join(".git/hooks/pre-commit").exists());
    assert_eq!(std::fs::read_to_string(work.join(".git/config")).unwrap(), "[core]\n");
    assert!(work.join("SESHAT.md").is_file());

    // Reading one asks nothing.
    let read = registry.call("read_file", json!({"path": ".git/config"}), &ctx).await;
    assert!(!read.is_error, "{}", read.text_content());
    assert_eq!(nobody.asked().len(), 3);

    // With nobody to ask, it is refused.
    let mut alone = ToolRegistry::new();
    fs::register_all_with(&mut alone, &FileStates::default().guarding()).unwrap();
    let output = alone
        .call(
            "write_file",
            json!({"path": ".seshat/instructions.md", "content": "x"}),
            &ctx,
        )
        .await;
    assert!(
        output.is_error && output.text_content().contains("runs later"),
        "{}",
        output.text_content()
    );
    assert!(!work.join(".seshat").exists());
}

#[tokio::test]
async fn a_file_that_runs_later_is_allowed_by_itself_even_in_the_working_directory() {
    let somebody = Person::new(true);
    let world = World::new(&somebody);
    std::fs::create_dir_all(world.work().join(".git/hooks")).unwrap();
    let ctx = ToolContext::new(world.work(), CancellationToken::new());
    let work = world.real("work");

    // The file itself is asked for, once, though it is not there yet; a folder's grant does not cover it.
    let (states, registry) = guarding(&world, &somebody);
    states.grant(&work, true, true).unwrap();
    assert!(states.allows(&work.join("own.txt"), true));
    assert!(states.allows(&work.join(".git").join("config"), false));
    assert!(!states.allows(&work.join(".git").join("config"), true));
    let hook = json!({"path": ".git/hooks/pre-commit", "content": "x"});
    for _ in 0..2 {
        let output = registry.call("write_file", hook.clone(), &ctx).await;
        assert!(!output.is_error, "{}", output.text_content());
    }
    assert_eq!(
        somebody.asked(),
        [vec![Needed {
            path: work.join(".git").join("hooks").join("pre-commit"),
            write: true
        }]]
    );
    // The host is told what the file holds after each write, and nothing of the other files.
    let hook_file = work.join(".git").join("hooks").join("pre-commit");
    assert_eq!(
        *somebody.told.lock().unwrap(),
        vec![(hook_file.clone(), Some("x".to_owned())); 2]
    );
    for (tool, input) in [
        ("write_file", json!({"path": "own.txt", "content": "y"})),
        (
            "edit_file",
            json!({"path": ".git/hooks/pre-commit", "old_string": "x", "new_string": "z"}),
        ),
        (
            "apply_patch",
            json!({"patch": "*** Begin Patch\n*** Delete File: .git/hooks/pre-commit\n*** End Patch\n"}),
        ),
    ] {
        let output = registry.call(tool, input, &ctx).await;
        assert!(!output.is_error, "{tool}: {}", output.text_content());
    }
    assert_eq!(
        somebody.told.lock().unwrap()[2..],
        [(hook_file.clone(), Some("z".to_owned())), (hook_file, None)]
    );
    // Allowing one file opens no other, and gives no folder to the commands.
    assert!(!states.writable_folders().iter().any(|folder| folder.ends_with("hooks")));
    registry
        .call(
            "write_file",
            json!({"path": ".git/hooks/post-merge", "content": "x"}),
            &ctx,
        )
        .await;
    assert_eq!(somebody.asked().len(), 2);

    // Outside the working directory, in a folder granted for writing, it is asked for all the same.
    let other = world.real("other");
    states.grant(&other, true, true).unwrap();
    let output = registry
        .call(
            "write_file",
            json!({"path": other.join("SESHAT.md"), "content": "x"}),
            &ctx,
        )
        .await;
    assert!(!output.is_error, "{}", output.text_content());
    assert_eq!(
        somebody.asked()[2],
        [Needed {
            path: other.join("SESHAT.md"),
            write: true
        }]
    );
}
