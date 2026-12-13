//! [`MsbCli`]: the micro-VMs of Microsandbox, driven through its `msb` program.
//!
//! Through the program and not its Rust library: the library is beta and brings a runtime of its own into every build, the
//! program is the documented surface, and the seam ([`Vmm`]) lets the library replace it later without touching the place.

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use seshat_tools_process::process::{Executor, Outcome, ProcessCommand};
use tokio_util::sync::CancellationToken;

use crate::vmm::{VmError, VmFuture, VmSpec, Vmm, VmmInfo};

/// How long a management command of the program may take (the first boot pulls an image).
const MANAGE_TIMEOUT: Duration = Duration::from_mins(10);

/// The variables the program needs from the person's environment beyond the usual few: on Windows it cannot start without its
/// system folder, its temporary folder and the person's profile.
pub const PROGRAM_ENV: &[&str] = &[
    "SystemRoot",
    "SYSTEMROOT",
    "windir",
    "ComSpec",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ALLUSERSPROFILE",
    "TEMP",
    "TMP",
    "XDG_RUNTIME_DIR",
    "XDG_DATA_HOME",
    "MSB_HOME",
];

/// What a command of the program inherits: the usual variables and [`PROGRAM_ENV`].
pub(crate) fn inherited() -> impl Iterator<Item = &'static str> {
    seshat_tools_process::process::DEFAULT_INHERITED_ENV
        .iter()
        .copied()
        .chain(PROGRAM_ENV.iter().copied())
}

/// The arguments of `msb create` for `spec`. Pure, so that each thing a profile can ask for is tested.
#[must_use]
pub fn create_args(spec: &VmSpec) -> Vec<String> {
    let mut args = vec!["create".to_owned(), "--name".to_owned(), spec.name.clone()];
    if let Some(cpus) = spec.cpus {
        args.extend(["--cpus".to_owned(), cpus.to_string()]);
    }
    if let Some(memory) = spec.memory_mb {
        args.extend(["--memory".to_owned(), format!("{memory}M")]);
    }
    for (host, guest, writable) in &spec.shared {
        args.extend(["--mount-dir".to_owned(), mount_value(host, guest, *writable)]);
    }
    for (name, guest, writable) in &spec.volumes {
        args.extend(["--mount-named".to_owned(), mount_value(name, guest, *writable)]);
    }
    for (key, value) in &spec.labels {
        args.extend(["--label".to_owned(), format!("{key}={value}")]);
    }
    // A list of destinations is a closed network with a door for each: nothing else resolves or connects.
    if spec.no_network || !spec.allow.is_empty() {
        args.extend(["--net-default".to_owned(), "deny".to_owned()]);
    }
    for rule in &spec.allow {
        args.extend(["--net-rule".to_owned(), rule.clone()]);
    }
    if let Some(user) = &spec.user {
        args.extend(["--user".to_owned(), user.clone()]);
    }
    args.push("--security".to_owned());
    args.push("restricted".to_owned());
    // The image comes last, after `--`, so that a name that looks like an option is never taken for one.
    args.push("--".to_owned());
    args.push(spec.image.clone());
    args
}

fn mount_value(source: &str, guest: &str, writable: bool) -> String {
    if writable {
        format!("{source}:{guest}")
    } else {
        format!("{source}:{guest}:ro")
    }
}

/// The program `msb`, run as a process of the host.
///
/// Its management commands are run directly, never through the host's executor: that one puts every process in a job that
/// ends with it (and, on Windows, refuses a child to leave it), while `msb create` starts a machine that must outlive the
/// command that made it. Only the commands of a session, `msb exec`, go through an executor.
pub struct MsbCli {
    program: OsString,
    home: Option<OsString>,
    runner: Option<Arc<dyn Executor>>,
}

impl MsbCli {
    /// `program` is `msb`, or the path of it.
    #[must_use]
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            home: None,
            runner: None,
        }
    }

    /// Keeps the program's state (`MSB_HOME`) in `home` instead of the person's default folder.
    #[must_use]
    pub fn with_home(mut self, home: impl Into<OsString>) -> Self {
        self.home = Some(home.into());
        self
    }

    /// With another way to run the program: for tests.
    #[must_use]
    pub fn with_runner(mut self, runner: Arc<dyn Executor>) -> Self {
        self.runner = Some(runner);
        self
    }

    /// The program's name, to show.
    #[must_use]
    pub fn program(&self) -> String {
        self.program.to_string_lossy().into_owned()
    }

    /// Runs one management command to its end: its standard output, or what it said when it failed.
    async fn manage(&self, args: Vec<String>) -> Result<String, VmError> {
        let (code, stdout, stderr) = if let Some(runner) = &self.runner {
            let command = ProcessCommand::new(&self.program, ".")
                .args(args.iter().map(OsString::from))
                .inherit_env(inherited())
                .timeout(MANAGE_TIMEOUT);
            let command = match &self.home {
                Some(home) => command.env("MSB_HOME", home),
                None => command,
            };
            let out = runner
                .execute(&command, &CancellationToken::new())
                .await
                .map_err(|error| VmError(format!("`{}` could not run: {error}", self.program())))?;
            match out.outcome {
                Outcome::Exited { code } => (code, out.stdout, out.stderr),
                _ => return Err(VmError(format!("`{} {}` took too long", self.program(), args[0]))),
            }
        } else {
            let mut command = tokio::process::Command::new(&self.program);
            command
                .args(&args)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true);
            if let Some(home) = &self.home {
                command.env("MSB_HOME", home);
            }
            let output = tokio::time::timeout(MANAGE_TIMEOUT, command.output())
                .await
                .map_err(|_| VmError(format!("`{} {}` took too long", self.program(), args[0])))?
                .map_err(|error| VmError(format!("`{}` could not run: {error}", self.program())))?;
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )
        };
        if code == Some(0) {
            Ok(stdout)
        } else {
            Err(VmError(format!(
                "`{} {}` failed: {}",
                self.program(),
                args[0],
                stderr.trim()
            )))
        }
    }
}

impl Vmm for MsbCli {
    fn probe(&self) -> VmFuture<'_, VmmInfo> {
        Box::pin(async move {
            let version = self.manage(vec!["--version".to_owned()]).await?;
            Ok(VmmInfo {
                version: version.trim().to_owned(),
            })
        })
    }

    fn create<'a>(&'a self, spec: &'a VmSpec) -> VmFuture<'a, ()> {
        Box::pin(async move { self.manage(create_args(spec)).await.map(|_| ()) })
    }

    fn start<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.manage(vec!["start".into(), "--".into(), name.into()])
                .await
                .map(|_| ())
        })
    }

    fn stop<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.manage(vec!["stop".into(), "--".into(), name.into()])
                .await
                .map(|_| ())
        })
    }

    fn remove<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.manage(vec!["rm".into(), "--force".into(), "--".into(), name.into()])
                .await
                .map(|_| ())
        })
    }

    fn list_by_label<'a>(&'a self, label: &'a str) -> VmFuture<'a, Vec<String>> {
        Box::pin(async move {
            let out = self
                .manage(vec!["list".into(), "--quiet".into(), "--label".into(), label.into()])
                .await?;
            Ok(out
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect())
        })
    }
}
