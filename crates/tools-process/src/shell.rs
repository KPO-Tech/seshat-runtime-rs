//! The shell tool (feature `shell`): one script, run by a shell, on the process helper.
//!
//! The script is passed to the shell as one argv entry (`bash -c <script>`); nothing else the model writes reaches
//! the command line. The script itself can do anything the shell can: confining it is the job of permissions and of
//! the sandbox, in later steps.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use seshat_core_types::ErrorKind;

use crate::jobs::Jobs;
use crate::process::{Executor, HostExecutor, Outcome, ProcessCommand, Writable};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// The language a [`Shell`] speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShellKind {
    /// `bash` or `sh`.
    Posix,
    /// `pwsh` or Windows `PowerShell`.
    PowerShell,
}

/// How a script is run: `program`, then `args`, then the script as the last argument.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Shell {
    /// The shell program.
    pub program: PathBuf,
    /// The arguments before the script, such as `-c`.
    pub args: Vec<OsString>,
    /// The language it speaks.
    pub kind: ShellKind,
}

impl Shell {
    /// A POSIX shell: `program -c <script>`.
    #[must_use]
    pub fn posix(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: vec!["-c".into()],
            kind: ShellKind::Posix,
        }
    }

    /// `PowerShell`: `program -NoProfile -NonInteractive -Command <script>`.
    #[must_use]
    pub fn powershell(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into()],
            kind: ShellKind::PowerShell,
        }
    }

    /// The best shell of this system. On Unix `bash`, else `sh`. On Windows a `bash.exe` on `PATH` that is not the
    /// WSL launcher (which would run the script in Linux), else Git Bash in its usual place, else `pwsh`, else
    /// Windows `PowerShell`.
    #[must_use]
    pub fn detect() -> Self {
        if cfg!(windows) {
            if let Some(bash) = on_path("bash.exe", |path| !is_wsl_launcher(path)) {
                return Self::posix(bash);
            }
            if let Some(files) = std::env::var_os("ProgramFiles") {
                let git_bash = Path::new(&files).join("Git").join("bin").join("bash.exe");
                if git_bash.is_file() {
                    return Self::posix(git_bash);
                }
            }
            if let Some(pwsh) = on_path("pwsh.exe", |_| true) {
                return Self::powershell(pwsh);
            }
            return Self::powershell("powershell.exe");
        }
        Self::posix(on_path("bash", |_| true).unwrap_or_else(|| PathBuf::from("sh")))
    }
}

impl Shell {
    /// `PowerShell` on this system: `pwsh` on `PATH`, else, on Windows, Windows `PowerShell`. For a host that offers
    /// it beside a POSIX shell.
    #[must_use]
    pub fn detect_powershell() -> Option<Self> {
        let pwsh = if cfg!(windows) { "pwsh.exe" } else { "pwsh" };
        if let Some(program) = on_path(pwsh, |_| true) {
            return Some(Self::powershell(program));
        }
        cfg!(windows).then(|| Self::powershell("powershell.exe"))
    }
}

fn on_path(name: &str, accept: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file() && accept(candidate))
}

/// `System32\bash.exe` and the `WindowsApps` alias start WSL.
fn is_wsl_launcher(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.contains("\\windows\\system32\\") || lower.contains("\\windowsapps\\")
}

/// Arguments of the shell tool.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct BashArgs {
    /// The script to run, in the shell's language. It runs in the working directory.
    pub command: String,
    /// Seconds before the command is stopped. Default: 120; at most 600. Not for a background command.
    pub timeout_secs: Option<u64>,
    /// Run it in the background and answer at once with a job id: for servers, watchers and other long commands.
    /// Read it with `job_output`, give it input with `write_stdin`, stop it with `job_kill`.
    pub run_in_background: Option<bool>,
}

/// Runs a script with a shell. Its name is `bash` for a POSIX shell and `powershell` for `PowerShell`, and its
/// description names the shell, so the model writes the right language.
#[derive(Clone)]
pub struct Bash {
    shell: Shell,
    executor: Arc<dyn Executor>,
    jobs: Option<Jobs>,
    writable: Option<Writable>,
    name: &'static str,
    description: String,
    /// The timeout when the model sets none.
    pub default_timeout: Duration,
    /// The longest timeout the model may ask for.
    pub max_timeout: Duration,
    /// Bytes kept per output stream.
    pub output_limit: usize,
}

impl Bash {
    /// The tool for `shell`, with a 2 minute default timeout, a 10 minute cap and 32 KiB kept per stream.
    #[must_use]
    pub fn new(shell: Shell) -> Self {
        let program = shell
            .program
            .file_stem()
            .map_or_else(|| "the shell".into(), |stem| stem.to_string_lossy());
        let (name, description) = match shell.kind {
            ShellKind::PowerShell => (
                "powershell",
                format!(
                    "Run a PowerShell script ({program}) in the working directory. Returns the exit code, the output \
                     and the errors. The command and everything it starts are stopped at the timeout."
                ),
            ),
            _ => (
                "bash",
                format!(
                    "Run a shell script ({program} -c) in the working directory. Returns the exit code, the output \
                     and the errors. The command and everything it starts are stopped at the timeout; a background \
                     process does not outlive the call."
                ),
            ),
        };
        Self {
            shell,
            executor: Arc::new(HostExecutor),
            jobs: None,
            writable: None,
            name,
            description,
            default_timeout: Duration::from_mins(2),
            max_timeout: Duration::from_mins(10),
            output_limit: 32 * 1024,
        }
    }

    /// Runs its scripts through `executor` (a sandbox) instead of on the host.
    #[must_use]
    pub fn with_executor(mut self, executor: Arc<dyn Executor>) -> Self {
        self.executor = executor;
        self
    }

    /// Lets the model run commands in the background, as `jobs`; their executor is the one `jobs` was made with.
    #[must_use]
    pub fn with_jobs(mut self, jobs: Jobs) -> Self {
        self.jobs = Some(jobs);
        self.description.push_str(
            " With run_in_background, it answers at once with a job id instead: read the job with job_output, give \
             it input with write_stdin, stop it with job_kill.",
        );
        self
    }

    /// Gives each command, in the background too, the folders it may write besides the working directory.
    #[must_use]
    pub fn with_writable(mut self, writable: Writable) -> Self {
        self.writable = Some(writable);
        self
    }

    /// Adds `note` to the description the model reads: what the host's shells let a command do, say.
    #[must_use]
    pub fn with_note(mut self, note: &str) -> Self {
        self.description.push(' ');
        self.description.push_str(note);
        self
    }

    /// The command that runs `script` in `ctx`'s working directory.
    fn command(&self, script: &str, ctx: &ToolContext) -> ProcessCommand {
        ProcessCommand::new(&self.shell.program, &ctx.working_dir)
            .args(&self.shell.args)
            .arg(script)
            .writable(self.writable.as_ref().map(Writable::folders).unwrap_or_default())
    }

    /// The shell it runs scripts with.
    #[must_use]
    pub fn shell(&self) -> &Shell {
        &self.shell
    }
}

impl std::fmt::Debug for Bash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bash")
            .field("shell", &self.shell)
            .field("name", &self.name)
            .field("default_timeout", &self.default_timeout)
            .field("max_timeout", &self.max_timeout)
            .field("output_limit", &self.output_limit)
            .field("jobs", &self.jobs)
            .finish_non_exhaustive()
    }
}

impl Default for Bash {
    /// The tool for [`Shell::detect`].
    fn default() -> Self {
        Self::new(Shell::detect())
    }
}

impl TypedTool for Bash {
    type Args = BashArgs;

    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    async fn run(&self, args: BashArgs, ctx: &ToolContext) -> ToolOutput {
        if args.command.trim().is_empty() {
            return ToolOutput::error("`command` is empty");
        }
        if args.run_in_background == Some(true) {
            let Some(jobs) = &self.jobs else {
                return ToolOutput::error("background commands are not available here");
            };
            let command = self.command(&args.command, ctx);
            return match jobs.start(command, &args.command).await {
                Ok(id) => {
                    let mut output = ToolOutput::text(format!(
                        "started {id} in the background (stopped after {} s at most). Read it with job_output, \
                         stop it with job_kill.",
                        jobs.limits().lifetime.as_secs()
                    ));
                    output.structured = Some(serde_json::json!({ "job_id": id }));
                    output
                }
                Err(problem) => ToolOutput::error(problem),
            };
        }
        let timeout = args
            .timeout_secs
            .map_or(self.default_timeout, Duration::from_secs)
            .min(self.max_timeout);
        let command = self
            .command(&args.command, ctx)
            .timeout(timeout)
            .output_limit(self.output_limit);
        let output = match self.executor.execute(&command, &ctx.cancel).await {
            Ok(output) => output,
            Err(error) if error.kind() == ErrorKind::Cancelled => {
                return ToolOutput::error("the command was cancelled");
            }
            Err(error) => return ToolOutput::error(error.message().to_owned()),
        };
        let mut text = match output.outcome {
            Outcome::Exited { code: Some(code) } => format!("exit code {code}"),
            Outcome::Exited { code: None } => "ended by a signal".to_owned(),
            Outcome::TimedOut => format!(
                "timed out after {} s; the command and what it started were stopped",
                timeout.as_secs()
            ),
        };
        let stdout = output.stdout.trim_end();
        let stderr = output.stderr.trim_end();
        if !stdout.is_empty() {
            text.push('\n');
            text.push_str(stdout);
        }
        if !stderr.is_empty() {
            text.push_str("\n[stderr]\n");
            text.push_str(stderr);
        }
        if stdout.is_empty() && stderr.is_empty() {
            text.push_str("\n(no output)");
        }
        for violation in &output.violations {
            text.push_str("\n[refused by the sandbox] ");
            text.push_str(violation);
        }
        if output.success() {
            ToolOutput::text(text)
        } else {
            ToolOutput::error(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::is_wsl_launcher;

    #[test]
    fn the_wsl_launchers_are_recognized() {
        assert!(is_wsl_launcher(Path::new(r"C:\Windows\System32\bash.exe")));
        assert!(is_wsl_launcher(Path::new(
            r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\bash.exe"
        )));
        assert!(!is_wsl_launcher(Path::new(r"C:\Program Files\Git\bin\bash.exe")));
    }
}
