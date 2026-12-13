//! The git block of the runtime context: where the work stands, in a few lines.
//!
//! It names the branch and counts the files that changed, and it names no file: a file name is repository content, and
//! the agent can list the files with one command when it needs them. The branch name is filtered for the same reason: it
//! comes from the repository, which the person may not trust, and the runtime context is part of the system prompt, so a
//! name that is not plainly a branch name is dropped rather than quoted.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Each git call is bounded by this, so a slow or hung repository cannot stall a turn.
const TIMEOUT: Duration = Duration::from_secs(2);

/// The most of a git answer that is read; the rest is thrown away as it comes, so git never blocks on a full pipe.
const MAX_OUTPUT: u64 = 8 << 20;

/// The longest branch name that reaches the prompt.
const MAX_BRANCH: usize = 80;

/// The git block for `working_directory`, or `None` outside a git work tree, when git is not installed, or when it does
/// not answer in time.
#[must_use]
pub fn git_context(working_directory: &Path) -> Option<String> {
    if working_directory.as_os_str().is_empty() {
        return None;
    }
    if run(working_directory, &["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return None;
    }
    let branch = match run(working_directory, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        Some(name) => branch_name(name.trim()),
        None => "(detached HEAD)".to_owned(),
    };
    let Some(status) = run(working_directory, &["status", "--porcelain"]) else {
        return Some(format!("# Git\n\nbranch: {branch}"));
    };
    let (mut changed, mut untracked) = (0_usize, 0_usize);
    for line in status.lines() {
        if line.starts_with("??") {
            untracked += 1;
        } else if !line.trim().is_empty() {
            changed += 1;
        }
    }
    let state = if changed + untracked == 0 {
        "clean".to_owned()
    } else {
        format!("{changed} modified or staged, {untracked} untracked")
    };
    Some(format!("# Git\n\nbranch: {branch}\nworking tree: {state}"))
}

/// The branch name if it is only `A-Z a-z 0-9 . _ / -` and at most 80 characters, else `(unnamed)`.
fn branch_name(name: &str) -> String {
    let plain = !name.is_empty()
        && name.chars().count() <= MAX_BRANCH
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'));
    if plain { name.to_owned() } else { "(unnamed)".to_owned() }
}

/// Runs `git -C dir args...` (the arguments are passed as they are, never through a shell) and returns what it printed
/// when it succeeded in time.
fn run(dir: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // No console window flashing up for each call.
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.by_ref().take(MAX_OUTPUT).read_to_end(&mut text);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        text
    });
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = reader.join().ok()?;
    status.filter(std::process::ExitStatus::success)?;
    Some(String::from_utf8_lossy(&text).into_owned())
}
