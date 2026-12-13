//! A project's checks (feature `shell`, 14.20b): its test, lint and build commands, run by the host.
//!
//! The commands are the person's: [`detect`] proposes them from the project's files, the person confirms or changes
//! them, and the [`RunChecks`] tool runs only confirmed ones. The tool's answer is built from the exit codes, not from
//! anything the model writes, and the host keeps the results ([`RunChecks::on_run`]) so a review reads them, not the
//! model's account of them.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use seshat_core_types::ErrorKind;

use crate::process::{Executor, HostExecutor, Outcome, ProcessCommand};
use crate::shell::Shell;
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// The most checks a project keeps, the longest name and the longest command.
pub const MAX_CHECKS: usize = 20;
const MAX_NAME_CHARS: usize = 40;
const MAX_COMMAND_CHARS: usize = 2000;
/// The characters kept from the end of each stream.
pub const TAIL_CHARS: usize = 2000;

/// One check: a name to show and a command for the shell, run in the project's folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// A short name, unique in the project: `test`, `lint`, `build`...
    pub name: String,
    /// The script the shell runs.
    pub command: String,
}

impl Check {
    /// A check called `name` running `command`.
    #[must_use]
    pub fn new(name: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
        }
    }
}

/// Checks the person may keep: trimmed, with names and commands not empty, names unique, and not too many.
///
/// # Errors
/// What is wrong, in a sentence for the person.
pub fn validate(checks: Vec<Check>) -> Result<Vec<Check>, String> {
    if checks.len() > MAX_CHECKS {
        return Err(format!("a project has at most {MAX_CHECKS} checks"));
    }
    let mut kept: Vec<Check> = Vec::with_capacity(checks.len());
    for check in checks {
        let name = check.name.trim();
        let command = check.command.trim();
        if name.is_empty() {
            return Err("a check needs a name".to_owned());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!("a check's name is at most {MAX_NAME_CHARS} characters"));
        }
        if command.is_empty() {
            return Err(format!("the check `{name}` has no command"));
        }
        if command.chars().count() > MAX_COMMAND_CHARS {
            return Err(format!("a check's command is at most {MAX_COMMAND_CHARS} characters"));
        }
        if kept.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
            return Err(format!("two checks are called `{name}`"));
        }
        kept.push(Check::new(name, command));
    }
    Ok(kept)
}

/// The checks the files at the root of `dir` suggest, to show the person before any runs: Rust (`Cargo.toml`),
/// JavaScript (`package.json` scripts, with the package manager its lock file names), Go (`go.mod`), Python
/// (`pyproject.toml`, the tools it names) and a `Makefile` with a `check` target. Nothing is run to find them.
#[must_use]
pub fn detect(dir: &Path) -> Vec<Check> {
    let mut found: Vec<(&str, String, String)> = Vec::new();
    if dir.join("Cargo.toml").is_file() {
        found.push((
            "cargo",
            "lint".into(),
            "cargo clippy --all-targets -- -D warnings".into(),
        ));
        found.push(("cargo", "test".into(), "cargo test".into()));
    }
    if let Some(scripts) = package_scripts(dir) {
        let manager = package_manager(dir);
        for script in ["typecheck", "lint", "test", "build"] {
            let Some(body) = scripts.get(script).and_then(serde_json::Value::as_str) else {
                continue;
            };
            // npm init's placeholder fails on purpose: it is no test.
            if script == "test" && body.contains("no test specified") {
                continue;
            }
            found.push((manager, script.into(), format!("{manager} run {script}")));
        }
    }
    if dir.join("go.mod").is_file() {
        found.push(("go", "lint".into(), "go vet ./...".into()));
        found.push(("go", "test".into(), "go test ./...".into()));
        found.push(("go", "build".into(), "go build ./...".into()));
    }
    if let Ok(pyproject) = std::fs::read_to_string(dir.join("pyproject.toml")) {
        for (tool, name, command) in [
            ("ruff", "lint", "ruff check ."),
            ("mypy", "typecheck", "mypy ."),
            ("pytest", "test", "pytest"),
        ] {
            if pyproject.contains(tool) {
                found.push(("python", name.into(), command.into()));
            }
        }
    }
    if let Ok(makefile) = std::fs::read_to_string(dir.join("Makefile"))
        && makefile.lines().any(|line| line.starts_with("check:"))
    {
        found.push(("make", "check".into(), "make check".into()));
    }
    // A name two ecosystems share says which one it is.
    let mut checks: Vec<Check> = Vec::with_capacity(found.len());
    for (index, (tool, name, command)) in found.iter().enumerate() {
        let shared = found
            .iter()
            .enumerate()
            .any(|(other, (_, n, _))| other != index && n == name);
        let name = if shared {
            format!("{name} ({tool})")
        } else {
            name.clone()
        };
        checks.push(Check::new(name, command.clone()));
    }
    checks
}

fn package_scripts(dir: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let package: serde_json::Value = serde_json::from_str(&text).ok()?;
    package.get("scripts")?.as_object().cloned()
}

fn package_manager(dir: &Path) -> &'static str {
    if dir.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if dir.join("yarn.lock").is_file() {
        "yarn"
    } else if dir.join("bun.lockb").is_file() || dir.join("bun.lock").is_file() {
        "bun"
    } else {
        "npm"
    }
}

/// How one check ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CheckResult {
    /// The check's name.
    pub name: String,
    /// The command that ran.
    pub command: String,
    /// It exited by itself with code 0.
    pub passed: bool,
    /// Its exit code, when it exited by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// It ran past its time and was stopped.
    #[serde(default)]
    pub timed_out: bool,
    /// How long it ran, in milliseconds.
    pub duration_ms: u64,
    /// The end of its standard output.
    #[serde(default)]
    pub stdout_tail: String,
    /// The end of its standard error.
    #[serde(default)]
    pub stderr_tail: String,
    /// Why it could not run at all (the shell missing, the folder gone), when it could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl CheckResult {
    /// A line for the model and the person: `passed test: cargo test (exit code 0, 12.3 s)`.
    #[must_use]
    pub fn line(&self) -> String {
        let how = match (&self.error, self.timed_out, self.exit_code) {
            (Some(error), _, _) => format!("could not run: {error}"),
            (None, true, _) => "timed out".to_owned(),
            (None, false, Some(code)) => format!("exit code {code}"),
            (None, false, None) => "ended by a signal".to_owned(),
        };
        #[allow(clippy::cast_precision_loss)] // a duration shown to a tenth of a second
        let seconds = self.duration_ms as f64 / 1000.0;
        let verdict = if self.passed { "passed" } else { "FAILED" };
        format!("{verdict} {}: `{}` ({how}, {seconds:.1} s)", self.name, self.command)
    }
}

/// The last `max` characters of `text`, from a character boundary.
#[must_use]
pub fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    text.chars().skip(count - max).collect()
}

/// What happens to the results of a run: the host keeps them.
pub type OnRun = Arc<dyn Fn(&[CheckResult]) + Send + Sync>;

/// Arguments of `run_checks`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunChecksArgs {
    /// The names of the checks to run; all of them when left out.
    pub only: Option<Vec<String>>,
}

/// The `run_checks` tool: runs the project's confirmed checks one after the other and answers with how each ended.
#[derive(Clone)]
pub struct RunChecks {
    confirmed: Option<Vec<Check>>,
    found: Vec<Check>,
    shell: Shell,
    executor: Arc<dyn Executor>,
    on_run: Option<OnRun>,
    /// The time each check has.
    pub timeout: Duration,
    description: String,
}

impl RunChecks {
    /// The tool for a project whose confirmed checks are `confirmed` (`None` while the person has not confirmed any;
    /// `found` is then what [`detect`] proposed), run with `shell` on the host.
    #[must_use]
    pub fn new(confirmed: Option<Vec<Check>>, found: Vec<Check>, shell: Shell) -> Self {
        let names = confirmed.as_ref().map_or_else(String::new, |checks| {
            let names: Vec<&str> = checks.iter().map(|c| c.name.as_str()).collect();
            format!(" This project's checks: {}.", names.join(", "))
        });
        Self {
            confirmed,
            found,
            shell,
            executor: Arc::new(HostExecutor),
            on_run: None,
            timeout: Duration::from_mins(10),
            description: format!(
                "Run the project's checks (its tests, lint, build: commands the person confirmed) in the project's \
                 folder and get how each ended: passed or failed, the exit code, the duration and the end of the \
                 output of a failed one. Use it to know whether the work is done, rather than running those commands \
                 with the shell; report its results as they are.{names}"
            ),
        }
    }

    /// Runs the checks through `executor` (a sandbox) instead of on the host.
    #[must_use]
    pub fn with_executor(mut self, executor: Arc<dyn Executor>) -> Self {
        self.executor = executor;
        self
    }

    /// Hands each run's results to `on_run`.
    #[must_use]
    pub fn on_run(mut self, on_run: OnRun) -> Self {
        self.on_run = Some(on_run);
        self
    }

    async fn run_one(&self, check: &Check, ctx: &ToolContext) -> seshat_core_types::Result<CheckResult> {
        run_check(
            check,
            &self.shell,
            self.executor.as_ref(),
            &ctx.working_dir,
            self.timeout,
            &ctx.cancel,
        )
        .await
    }
}

/// Runs one check with `shell` in `dir` through `executor`, at most `timeout`: how it ended, whatever the command
/// printed. The host's own runs (a workflow's checks step, 14.20d) and the `run_checks` tool both go through it.
///
/// # Errors
/// Only [`ErrorKind::Cancelled`], when `cancel` fires; a command that cannot start is a result with its `error`.
pub async fn run_check(
    check: &Check,
    shell: &Shell,
    executor: &dyn Executor,
    dir: &Path,
    timeout: Duration,
    cancel: &tokio_util::sync::CancellationToken,
) -> seshat_core_types::Result<CheckResult> {
    let command = ProcessCommand::new(&shell.program, dir)
        .args(&shell.args)
        .arg(&check.command)
        .timeout(timeout)
        .output_limit(64 * 1024);
    let started = Instant::now();
    let ran = executor.execute(&command, cancel).await;
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut result = CheckResult {
        name: check.name.clone(),
        command: check.command.clone(),
        passed: false,
        exit_code: None,
        timed_out: false,
        duration_ms,
        stdout_tail: String::new(),
        stderr_tail: String::new(),
        error: None,
    };
    match ran {
        Ok(output) => {
            result.passed = output.success();
            result.exit_code = match output.outcome {
                Outcome::Exited { code } => code,
                Outcome::TimedOut => None,
            };
            result.timed_out = output.outcome == Outcome::TimedOut;
            result.stdout_tail = tail(output.stdout.trim_end(), TAIL_CHARS);
            result.stderr_tail = tail(output.stderr.trim_end(), TAIL_CHARS);
        }
        Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error),
        Err(error) => result.error = Some(error.message().to_owned()),
    }
    Ok(result)
}

impl std::fmt::Debug for RunChecks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunChecks")
            .field("confirmed", &self.confirmed)
            .field("found", &self.found)
            .field("shell", &self.shell)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl TypedTool for RunChecks {
    type Args = RunChecksArgs;

    fn name(&self) -> &'static str {
        "run_checks"
    }

    fn description(&self) -> &str {
        &self.description
    }

    async fn run(&self, args: RunChecksArgs, ctx: &ToolContext) -> ToolOutput {
        let Some(confirmed) = &self.confirmed else {
            let found = if self.found.is_empty() {
                "nothing was found in its files".to_owned()
            } else {
                let lines: Vec<String> = self
                    .found
                    .iter()
                    .map(|c| format!("- {}: `{}`", c.name, c.command))
                    .collect();
                format!("found in its files:\n{}", lines.join("\n"))
            };
            return ToolOutput::error(format!(
                "Nothing was run: the person has not confirmed this project's checks yet; {found}\nAsk them to \
                 confirm the checks on the project's page (Checks)."
            ));
        };
        if confirmed.is_empty() {
            return ToolOutput::error("Nothing was run: the person chose no checks for this project.");
        }
        let chosen: Vec<&Check> = match &args.only {
            Some(names) if !names.is_empty() => {
                if let Some(unknown) = names.iter().find(|n| !confirmed.iter().any(|c| &c.name == *n)) {
                    let known: Vec<&str> = confirmed.iter().map(|c| c.name.as_str()).collect();
                    return ToolOutput::error(format!(
                        "there is no check `{unknown}`; this project's checks: {}",
                        known.join(", ")
                    ));
                }
                confirmed.iter().filter(|c| names.contains(&c.name)).collect()
            }
            _ => confirmed.iter().collect(),
        };
        let mut results = Vec::with_capacity(chosen.len());
        for check in chosen {
            match self.run_one(check, ctx).await {
                Ok(result) => results.push(result),
                Err(_) => return ToolOutput::error("the checks were cancelled"),
            }
        }
        if let Some(on_run) = &self.on_run {
            on_run(&results);
        }
        let failed = results.iter().filter(|r| !r.passed).count();
        let mut text = if failed == 0 {
            format!("all {} checks passed", results.len())
        } else {
            format!("{failed} of {} checks FAILED", results.len())
        };
        for result in &results {
            text.push('\n');
            text.push_str(&result.line());
        }
        for result in results.iter().filter(|r| !r.passed) {
            let _ = write!(text, "\n\n--- the end of `{}` ---", result.name);
            if !result.stdout_tail.is_empty() {
                text.push('\n');
                text.push_str(&result.stdout_tail);
            }
            if !result.stderr_tail.is_empty() {
                text.push_str("\n[stderr]\n");
                text.push_str(&result.stderr_tail);
            }
        }
        let mut output = if failed == 0 {
            ToolOutput::text(text)
        } else {
            ToolOutput::error(text)
        };
        output.structured = Some(serde_json::json!({ "results": results }));
        output
    }
}
