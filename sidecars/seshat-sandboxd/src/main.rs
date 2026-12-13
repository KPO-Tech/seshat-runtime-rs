//! `seshat-sandboxd` — the execution sandbox sidecar of the Seshat runtime.
//!
//! The Go engine owns the agent loop, the tools, the providers and the
//! permission *policy* (who approves). This process owns the other half: given a
//! command, a working directory and limits, it runs the command inside the
//! identity this host can give it, and reports what it did — including, once the
//! remaining backends land, every attempt it refused.
//!
//! It never sees a prompt, a model, a token or a session. That is the point: the
//! surface an attacker could reach through it is a command line, not a
//! conversation.

mod accept;
#[cfg(windows)]
mod appcontainer;
mod confinement;
mod exec;
mod folder;
mod frame;
mod guard;
#[cfg(target_os = "linux")]
mod hide;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod pipes;
mod plan;
mod process;
#[cfg(windows)]
mod project;
mod server;

use std::io::{self, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The helper of the Linux backend (ADR 0015): confines itself, then becomes the command.
    #[cfg(target_os = "linux")]
    if args.first().map(String::as_str) == Some(linux::HELPER) {
        let err = linux::run_helper(&args[1..]);
        let _ = writeln!(io::stderr(), "seshat-sandboxd: {err}");
        std::process::exit(126);
    }
    // Whether a command can have mounts of its own here (23.8e): tried by this process, which ends with the answer.
    #[cfg(target_os = "linux")]
    if args.first().map(String::as_str) == Some(hide::PROBE) {
        std::process::exit(i32::from(hide::try_own().is_err()));
    }
    // `pipes <browser> <arguments>`: a browser on this process's two pipes, listening on no port (23.8h).
    #[cfg(windows)]
    if args.first().map(String::as_str) == Some("pipes") {
        match pipes::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(err) => {
                let _ = writeln!(io::stderr(), "seshat-sandboxd: {err}");
                std::process::exit(1);
            }
        }
    }
    // `probe`: what this host can enforce, as JSON, with no session. The app asks it before turning the sandbox on.
    #[cfg(target_os = "linux")]
    if args.first().map(String::as_str) == Some("probe") {
        probe();
        return;
    }
    // `check`, `prepare`, `release`, `repair` and `unrepair` a folder (23.1, 23.2, 23.4, 23.6), and `plan` and
    // `prepare-alone`, which prepare one in parts (23.10): one line of JSON, with no session.
    if let Some(
        verb @ ("check" | "plan" | "prepare" | "prepare-alone" | "release" | "repair" | "unrepair"),
    ) = args.first().map(String::as_str)
    {
        match about_folder(verb, &args[1..]) {
            Ok(answer) => println!("{answer}"),
            Err(err) => {
                let _ = writeln!(io::stderr(), "seshat-sandboxd: {err}");
                std::process::exit(1);
            }
        }
        return;
    }
    let command = match args.first().map(String::as_str) {
        Some("protect") => Some(protect as fn(&[String]) -> io::Result<()>),
        Some("unprotect") => Some(unprotect as fn(&[String]) -> io::Result<()>),
        Some("unguard") => Some(unguard as fn(&[String]) -> io::Result<()>),
        Some("accept") => Some(accept_file as fn(&[String]) -> io::Result<()>),
        _ => None,
    };
    if let Some(command) = command {
        if let Err(err) = command(&args[1..]) {
            let _ = writeln!(io::stderr(), "seshat-sandboxd: {err}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(err) = server::serve() {
        // stderr, never stdout: stdout is the protocol channel and a stray
        // message there would be read as a corrupt frame.
        let _ = writeln!(io::stderr(), "seshat-sandboxd: {err}");
        std::process::exit(1);
    }
}

/// `seshat-sandboxd check|plan|prepare|prepare-alone|repair|unrepair <folder>` and
/// `release <folder> [--entry] [<kept>...]`: what the sandbox can do in a folder, its preparation, whole or in parts,
/// the end of it, and the repair of one whose rights are another account's (see `folder` and `plan`).
fn about_folder(verb: &str, args: &[String]) -> io::Result<String> {
    let (dir, kept) = match args.split_first() {
        Some((dir, kept)) if verb == "release" || kept.is_empty() => (dir, kept),
        _ => return Err(io::Error::other(format!("usage: {verb} <folder>"))),
    };
    let dir = std::path::Path::new(dir);
    let answer = match verb {
        "check" => {
            let state = folder::check(dir);
            let ready = state == folder::State::Ready;
            serde_json::to_value(state).and_then(|mut answer| {
                if ready {
                    answer["prepared"] = folder::prepared(dir).into();
                }
                serde_json::to_string(&answer)
            })
        }
        "plan" => serde_json::to_string(&folder::plan(dir)?),
        "prepare" | "prepare-alone" => {
            // Whether marking had to give the account an entry of its own, which `release --entry` takes back.
            let entry = if verb == "prepare" {
                folder::prepare(dir)?
            } else {
                folder::prepare_alone(dir)?
            };
            Ok(format!(r#"{{"state":"prepared","entry":{entry}}}"#))
        }
        "release" => {
            let entry = kept.first().is_some_and(|first| first == "--entry");
            let kept: Vec<std::path::PathBuf> = kept
                .iter()
                .skip(usize::from(entry))
                .map(Into::into)
                .collect();
            folder::release(dir, &kept, entry)?;
            Ok(r#"{"state":"released"}"#.to_string())
        }
        "repair" => serde_json::to_string(&folder::repair(dir)?),
        _ => {
            folder::unrepair(dir)?;
            Ok(r#"{"state":"undone"}"#.to_string())
        }
    };
    answer.map_err(io::Error::other)
}

/// `seshat-sandboxd protect <capability-sid> <path>...`: writes the deny ACEs of the
/// `project` profile ahead of a session. A session's handshake is bounded, and a first
/// protection walks every file below the path, so a large folder is protected here, when
/// the client can wait and say what failed. A session then finds it done.
#[cfg(windows)]
fn protect(args: &[String]) -> io::Result<()> {
    let Some((sid, paths)) = args.split_first() else {
        return Err(io::Error::other(
            "usage: protect <capability-sid> <path>...",
        ));
    };
    for path in paths {
        project::protect(sid, std::path::Path::new(path))
            .map_err(|err| io::Error::other(format!("could not protect {path}: {err}")))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn protect(_args: &[String]) -> io::Result<()> {
    Err(io::Error::other(
        "nothing can be protected on this platform",
    ))
}

/// `seshat-sandboxd unprotect <capability-sid> <path>...`: takes back the deny ACEs of
/// the `project` profile. It is a command and not a frame because it has to work with
/// no session, after a crash, and when the sandbox is being turned off.
#[cfg(windows)]
fn unprotect(args: &[String]) -> io::Result<()> {
    let Some((sid, paths)) = args.split_first() else {
        return Err(io::Error::other(
            "usage: unprotect <capability-sid> <path>...",
        ));
    };
    for path in paths {
        project::unprotect(sid, std::path::Path::new(path))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn unprotect(_args: &[String]) -> io::Result<()> {
    Err(io::Error::other("nothing is protected on this platform"))
}

/// `seshat-sandboxd accept <file> [--gone]`: the runtime wrote a guarded file for the person, which now holds what is
/// on the input, or removed it (23.6b). A command that ends keeps that.
fn accept_file(args: &[String]) -> io::Result<()> {
    let (file, gone) = match args {
        [file] => (file, false),
        [file, flag] if flag == "--gone" => (file, true),
        _ => return Err(io::Error::other("usage: accept <file> [--gone]")),
    };
    let file = std::path::Path::new(file);
    if !file.is_absolute() {
        return Err(io::Error::other("accept names a file by its whole path"));
    }
    let private = accept::private()
        .ok_or_else(|| io::Error::other("this account has no folder to write it down in"))?;
    let holds = if gone {
        None
    } else {
        let mut bytes = Vec::new();
        io::Read::read_to_end(
            &mut io::Read::take(io::stdin().lock(), guard::KEPT_BYTES + 1),
            &mut bytes,
        )?;
        if bytes.len() as u64 > guard::KEPT_BYTES {
            return Err(io::Error::other("the file is too large to be one of these"));
        }
        let rights = file
            .symlink_metadata()
            .map(|metadata| guard::rights_of(&metadata))
            .unwrap_or_default();
        Some((bytes, rights))
    };
    accept::record(&private, file, holds)
}

/// `seshat-sandboxd unguard <capability-sid> <folder>...`: takes back what guards the files that run later in each
/// folder (23.6). A command, as `unprotect` is: it has to work with no session.
#[cfg(windows)]
fn unguard(args: &[String]) -> io::Result<()> {
    let Some((sid, folders)) = args.split_first() else {
        return Err(io::Error::other(
            "usage: unguard <capability-sid> <folder>...",
        ));
    };
    for folder in folders {
        project::unguard(sid, std::path::Path::new(folder))
            .map_err(|err| io::Error::other(format!("could not unguard {folder}: {err}")))?;
    }
    Ok(())
}

/// Nothing is written on the disk to guard a file here.
#[cfg(not(windows))]
fn unguard(_args: &[String]) -> io::Result<()> {
    Ok(())
}

/// `seshat-sandboxd probe`: the level, the capabilities and the reasons of the strictest profile this host gives.
#[cfg(target_os = "linux")]
fn probe() {
    let hello = frame::Hello {
        profile: frame::PROFILE_PROJECT.to_string(),
        ..frame::Hello::default()
    };
    let confinement = confinement::Confinement::detect(&hello);
    let report = serde_json::json!({
        "level": confinement.level(),
        "capabilities": confinement.capabilities(),
        "reasons": confinement.reasons(),
    });
    println!("{report}");
}
