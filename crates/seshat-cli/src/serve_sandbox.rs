//! The sandbox the agent's commands run in, started by `seshat-rs serve` (14.9f6b, ADR 0010): the sidecar `seshat-sandboxd` beside
//! this program (or the one `SESHAT_SANDBOXD` names, for a development window), on unless the person turned it off, the folders it
//! keeps unreadable protected, then started in the background. On Windows and Linux; elsewhere it stays off until a backend
//! exists. Until it runs, turns are refused rather than run on the machine; without a sidecar, the settings are left as they are.
//!
//! It lived in the Tauri shell; it belongs to the program that holds the host, so any window that starts it gets the sandbox.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use seshat_host::{Host, SandboxSettings};

/// The sidecar's program: `SESHAT_SANDBOXD`, else `seshat-sandboxd` beside this program.
fn sidecar() -> Option<PathBuf> {
    match std::env::var_os("SESHAT_SANDBOXD") {
        Some(path) if !path.is_empty() => Some(PathBuf::from(path)),
        _ => std::env::current_exe().ok().map(|exe| {
            exe.with_file_name(if cfg!(windows) {
                "seshat-sandboxd.exe"
            } else {
                "seshat-sandboxd"
            })
        }),
    }
}

/// Sets the sandbox up and starts it in the background; what could not be done is said on the error output.
pub(crate) fn start(host: &Arc<Host>, data_dir: &Path) {
    // Only Windows and Linux have a backend (Linux's is Landlock and seccomp, ADR 0015): elsewhere the sandbox stays off, and turns
    // run on the machine instead of being refused by a sandbox that cannot start.
    if !seshat_host::sandbox_supported() {
        eprintln!("seshat-rs: [the sandbox is not available on this platform yet; commands run on the machine]");
        return;
    }
    let Some(program) = sidecar() else {
        return;
    };
    if !program.is_file() {
        eprintln!("seshat-rs: [no sandbox program at {}]", program.display());
        return;
    }
    // On Linux the kernel decides: Landlock may be missing or disabled. The sidecar says so before the sandbox is turned on, so that
    // such a machine runs without it (said here) instead of refusing every turn.
    #[cfg(target_os = "linux")]
    if let Err(reason) = probe(&program) {
        eprintln!("seshat-rs: [the sandbox is off, commands run on the machine: {reason}]");
        return;
    }
    let env_path = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let defaults = seshat_host::default_deny_read(
        env_path(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).as_deref(),
        env_path("LOCALAPPDATA").as_deref(),
        env_path("APPDATA").as_deref(),
        data_dir,
    );
    let settings = match host.sandbox_prepare(program, defaults) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("seshat-rs: [the sandbox could not be set up: {error}]");
            return;
        }
    };
    if !settings.enabled {
        // Off: what an earlier run wrote in the folders commands were given is taken back (23.6).
        let host = Arc::clone(host);
        tokio::spawn(async move {
            if let Err(error) = host.sandbox_apply().await {
                eprintln!("seshat-rs: [the sandbox's marks could not be taken back: {error}]");
            }
        });
        return;
    }
    // Counted as starting from here, so a turn sent meanwhile waits for it.
    let start = host.sandbox_start(SandboxSettings::default(), settings);
    tokio::spawn(async move {
        if let Err(error) = start.await {
            eprintln!("seshat-rs: [the sandbox could not start: {error}]");
        }
    });
}

/// What `seshat-sandboxd probe` says this machine can enforce: `Ok` with the level when it is more than `none`, else why not.
#[cfg(target_os = "linux")]
fn probe(program: &Path) -> Result<String, String> {
    let output = std::process::Command::new(program)
        .arg("probe")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("the sandbox program could not be run: {e}"))?;
    read_probe(&String::from_utf8_lossy(&output.stdout))
}

/// The level in the answer of `seshat-sandboxd probe`, or the reasons it gives when the level is `none`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn read_probe(json: &str) -> Result<String, String> {
    let answer: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "the probe's answer is not JSON".to_owned())?;
    let level = answer["level"].as_str().unwrap_or("none");
    if level != "none" {
        return Ok(level.to_owned());
    }
    let reasons: Vec<&str> = answer["reasons"]
        .as_array()
        .map(|reasons| reasons.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    Err(if reasons.is_empty() {
        "it confines nothing here".to_owned()
    } else {
        reasons.join("; ")
    })
}

#[cfg(test)]
mod tests {
    use super::read_probe;

    #[test]
    fn a_probe_that_confines_gives_its_level_and_one_that_does_not_gives_its_reasons() {
        assert_eq!(
            read_probe(r#"{"level":"degraded","capabilities":["limits"],"reasons":["x"]}"#),
            Ok("degraded".to_owned())
        );
        assert_eq!(
            read_probe(r#"{"level":"none","capabilities":[],"reasons":["no sandbox: no Landlock","b"]}"#),
            Err("no sandbox: no Landlock; b".to_owned())
        );
        assert!(read_probe("not json").is_err());
        assert!(read_probe(r#"{"capabilities":[]}"#).is_err());
    }
}
