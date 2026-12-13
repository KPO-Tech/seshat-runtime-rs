//! What cannot work in a sandbox (23.7, [measured](../../../sidecars/seshat-sandboxd/docs/spike-windows-tools.md), and on
//! Linux 23.8d): said to the model beforehand, and in the result of a command that meets it.

use seshat_tools_process::process::ProcessOutput;

/// Added to what the shells say of themselves on Windows.
pub(crate) const WINDOWS_NOTE: &str = "On Windows, what uses the system's TLS cannot connect, in the sandbox or let out \
     of it: curl.exe, PowerShell's web requests, and .NET's and Cargo's downloads fail. Git, Node, Python, uv and Go \
     connect. Cargo and .NET build from what is already downloaded: for more, ask the person to run `cargo fetch` or \
     `dotnet restore` themselves. Cargo builds into a folder of the sandbox's own, which CARGO_TARGET_DIR names, not \
     into the project's target. pnpm works on a project installed in the sandbox; for one installed from the \
     person's pnpm store, run it with run_outside_sandbox. \
     Git has no credential helper in the sandbox: a push, or a private repository, goes through run_outside_sandbox. \
     ping does not work, and gh is not signed in.";

/// Added to what the shells say of themselves on Linux (23.8d).
pub(crate) const LINUX_NOTE: &str = "On Linux, npm, pip, uv and Go keep their caches in a folder of the sandbox's \
     own: what the person downloaded is not in them. Cargo builds from what is already downloaded and cannot write its \
     folder: for more, ask the person to run `cargo fetch` themselves.";

/// What a command that failed to write Cargo's folder is told on Linux.
const LINUX_CARGO: &str = "Cargo cannot write its folder in the sandbox: it builds from what is already downloaded. For \
     more, ask the person to run `cargo fetch` in this folder themselves";

/// What a command that met a limit of the Linux sandbox is told: Cargo's, which says it cannot write what it keeps.
pub(crate) fn met_on_linux(output: &ProcessOutput) -> Vec<String> {
    let said = format!("{}\n{}", output.stdout, output.stderr).to_lowercase();
    let kept = ["/registry/cache/", "/registry/src/", "/git/db/", "/git/checkouts/"];
    let cargo = said.contains("error:")
        && said.contains("permission denied")
        && kept.iter().any(|folder| said.contains(folder));
    cargo.then(|| LINUX_CARGO.to_owned()).into_iter().collect()
}

/// What a command that met a limit is told, with how that limit shows in its output, in lower case.
const LIMITS: [(&str, &[&str]); 7] = [
    (
        "Windows' TLS cannot connect here, nor in a command let out: use git, Node, Python, uv or Go, or ask the \
         person to run it themselves",
        &[
            "sec_e_no_credentials",
            "0x8009030e",
            "could not create ssl/tls secure channel",
            "the underlying connection was closed",
            // .NET's, in English and in French.
            "no credentials are available in the security package",
            "disponible dans le package de s",
        ],
    ),
    (
        "Cargo builds offline here, from what is already downloaded, and cannot download in the sandbox or let out of \
         it: ask the person to run `cargo fetch` in this folder themselves",
        &[
            "offline mode (via `--offline`)",
            "--offline was specified",
            "attempting to make an http request, but",
        ],
    ),
    (
        "Git has no credentials in the sandbox: a push, or a private repository, goes through run_outside_sandbox",
        &["could not read username for", "could not read password for"],
    ),
    (
        "ping does not work in the sandbox: ask a server over TCP instead",
        // Windows in English and in French; the accent may be lost to the code page.
        &["ping: transmit failed", "chec de la transmission"],
    ),
    (
        "gh is not signed in inside the sandbox: use the GitHub tools, or run it outside with run_outside_sandbox",
        &["gh auth login"],
    ),
    (
        "pnpm cannot lock its store in the sandbox: use npm or Yarn, or run it outside with run_outside_sandbox",
        &["err_pnpm_store_dir_open_operation_lock"],
    ),
    (
        "this project's packages come from another pnpm store than the sandbox's: run pnpm with run_outside_sandbox. \
         A project installed in the sandbox needs `pnpm install` once when the person takes it up outside",
        &["err_pnpm_unexpected_store"],
    ),
];

/// The limits `output` shows the command met, each as what to tell.
pub(crate) fn met(output: &ProcessOutput) -> Vec<String> {
    let said = format!("{}\n{}", output.stdout, output.stderr).to_lowercase();
    LIMITS
        .iter()
        .filter(|(_, signs)| signs.iter().any(|sign| said.contains(sign)))
        .map(|(tell, _)| (*tell).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use seshat_tools_process::process::{Outcome, ProcessOutput};

    use super::{met, met_on_linux};

    #[test]
    fn cargo_failing_to_write_its_folder_on_linux_is_known_and_nothing_else_is() {
        let output =
            |text: &str| ProcessOutput::new(Outcome::Exited { code: Some(101) }, String::new(), text.to_owned());
        let cargo = "  Downloaded nanoid v0.4.0\nerror: failed to open \
             `/home/a/.cargo/registry/cache/index.crates.io-1949/nanoid-0.4.0.crate`\n\nCaused by:\n  Permission denied \
             (os error 13)";
        let told = met_on_linux(&output(cargo));
        assert!(
            told.len() == 1 && told[0].contains("ask the person to run `cargo fetch`"),
            "{told:?}"
        );
        for other in [
            // A warning of an index not written, in a build that goes on.
            "warning: failed to write cache, path: /home/a/.cargo/registry/index/x, error: Permission denied (os error 13)",
            "error: failed to open `/home/a/project/out`: Permission denied",
            "error: could not compile `app`: see /home/a/.cargo/registry/src/x/lib.rs",
        ] {
            assert!(met_on_linux(&output(other)).is_empty(), "{other}");
        }
    }

    #[test]
    fn a_limit_is_known_by_what_the_tools_say_and_nothing_else_is() {
        let output = |text: &str| {
            // A pipe may end with success on a failed command: the exit code is not looked at.
            ProcessOutput::new(Outcome::Exited { code: Some(0) }, String::new(), text.to_owned())
        };
        for (said, about) in [
            (
                "curl: (35) schannel: AcquireCredentialsHandle failed: SEC_E_NO_CREDENTIALS (0x8009030e)",
                "TLS",
            ),
            (
                "The underlying connection was closed: An unexpected error occurred on a receive.",
                "TLS",
            ),
            (
                "error NU1301:   Authentication failed, see inner exception.\n  No credentials are available in the \
                 security package",
                "TLS",
            ),
            (
                "Aucune information d'identification disponible dans le package de s\u{e9}curit\u{e9}",
                "TLS",
            ),
            (
                "Error: ERR_PNPM_STORE_DIR_OPEN_OPERATION_LOCK\n  Failed to open the store operation lock",
                "pnpm",
            ),
            (
                "note: offline mode (via `--offline`) can sometimes cause surprising resolution failures",
                "cargo fetch",
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                "credentials",
            ),
            ("PING: transmit failed. General failure.", "ping"),
            (
                "PING : \u{fffd}chec de la transmission. D\u{fffd}faillance g\u{fffd}n\u{fffd}rale.",
                "ping",
            ),
            ("To get started with GitHub CLI, please run:  gh auth login", "gh"),
            (
                "Error: ERR_PNPM_UNEXPECTED_STORE\n  Unexpected store location",
                "another pnpm store",
            ),
        ] {
            let told = met(&output(said));
            assert!(told.len() == 1 && told[0].contains(about), "{said}: {told:?}");
        }
        assert!(met(&output("Compiling hello v0.1.0\nfatal: not a git repository")).is_empty());
    }
}
