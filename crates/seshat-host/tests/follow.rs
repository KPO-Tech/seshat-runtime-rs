//! A project that is followed (25.5), on real folders: an empty one given a repository, one with files left to the
//! person and the agent, and what is never followed.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use seshat_core_types::ErrorKind;
use seshat_host::{CancellationToken, Following, Host, NotFollowed};

struct World {
    dir: tempfile::TempDir,
    host: Host,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        Self { dir, host }
    }

    fn folder(&self, name: &str) -> PathBuf {
        let folder = self.dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    async fn following(&self, folder: &Path) -> Following {
        self.host.following(folder, &CancellationToken::new()).await.unwrap()
    }

    async fn follow(&self, folder: &Path) -> Following {
        self.host.follow(folder, &CancellationToken::new()).await.unwrap()
    }
}

fn write(folder: &Path, name: &str, content: &str) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// What `git` answers in `folder`; it must succeed.
fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git").args(args).current_dir(folder).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn an_empty_folder_is_given_a_repository_with_no_commit_where_secrets_do_not_show() {
    let world = World::new();
    let folder = world.folder("empty");
    write(&folder, "desktop.ini", "");
    assert_eq!(world.following(&folder).await, Following::Empty);
    assert!(!folder.join(".git").exists(), "looking writes nothing");
    assert_eq!(world.follow(&folder).await, Following::Followed);
    assert_eq!(world.following(&folder).await, Following::Followed);
    assert_eq!(git(&folder, &["count-objects"]).split_whitespace().next(), Some("0"));
    assert!(!folder.join(".git/hooks").exists(), "no template ran");

    // What is written from now on shows as new, secrets and fetched folders aside.
    for name in ["made.txt", ".env.example", ".env", "deploy.pem", "node_modules/lib.js"] {
        write(&folder, name, "x\n");
    }
    let changes = world
        .host
        .folder_changes(&folder, &CancellationToken::new())
        .await
        .unwrap();
    let listed: Vec<&str> = changes.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(listed, [".env.example", "made.txt"]);
}

#[tokio::test]
async fn a_folder_with_files_is_left_to_the_person() {
    let world = World::new();
    let folder = world.folder("work");
    write(&folder, "main.rs", "fn main() {}\n");
    assert_eq!(world.following(&folder).await, Following::Unfollowed);
    assert_eq!(world.follow(&folder).await, Following::Unfollowed);
    world.host.follow_if_empty(&folder, &CancellationToken::new()).await;
    assert!(!folder.join(".git").exists(), "nothing is made without their word");
}

#[tokio::test]
async fn a_folder_already_in_a_repository_is_left_as_it_is() {
    let world = World::new();
    let repo = world.folder("repo");
    git(&repo, &["init", "-q"]);
    let inner = world.folder("repo/inner");
    assert_eq!(world.following(&inner).await, Following::Followed);
    assert_eq!(world.follow(&inner).await, Following::Followed);
    assert!(!inner.join(".git").exists());
}

#[tokio::test]
async fn what_is_never_followed_is_refused_and_left_alone() {
    let world = World::new();
    // The person's real folder is only looked at: a test, or one run with a protection taken out, writes in the
    // folders it made and nowhere else.
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let home = home.expect("the tests have a home");
    assert_eq!(
        world.following(&home).await,
        Following::Refused {
            reason: NotFollowed::Home
        }
    );
    // A folder the person keeps out of reach, empty though it is: asked to follow it, the host makes nothing.
    let secret = world.folder("secret");
    let mut settings = world.host.sandbox_settings().unwrap();
    settings.deny_read = vec![secret.clone()];
    world.host.set_sandbox_settings(&settings).unwrap();
    assert_eq!(
        world.follow(&secret).await,
        Following::Refused {
            reason: NotFollowed::KeptOut
        }
    );
    assert!(!secret.join(".git").exists());
    let cancel = CancellationToken::new();
    for folder in [PathBuf::from("relative"), world.dir.path().join("missing")] {
        let refused = world.host.follow(&folder, &cancel).await.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{folder:?}");
    }
    // A caller that left makes nothing.
    let stopped = world.folder("stopped");
    cancel.cancel();
    let error = world.host.follow(&stopped, &cancel).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(!stopped.join(".git").exists());
}
