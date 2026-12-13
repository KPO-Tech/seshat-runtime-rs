//! Sandboxed execution for the Seshat agent library: commands run through `seshat-sandboxd`, the sidecar that owns
//! confinement (a separate process with its own reviewed system calls; this workspace has no `unsafe`).
//!
//! A [`Sandbox`] is a [`seshat_tools_process::process::Executor`]: give it to the shell tool with
//! `Bash::with_executor`. It runs one command at a time; [`Sandboxes`] runs several, each in a session of its own. Neither
//! falls back to the host: a missing sidecar, a level of `none`, a level below the one required, or a sidecar that
//! stopped is an error.
//!
//! ```no_run
//! use std::sync::Arc;
//! use seshat_agent_sandbox::{Level, Sandbox, SandboxConfig};
//! use seshat_tools_process::shell::Bash;
//!
//! # async fn example() -> seshat_core_types::Result<()> {
//! let sandbox = Sandbox::start(SandboxConfig::new("seshat-sandboxd").require(Level::Degraded)).await?;
//! println!("level {:?}, missing: {:?}", sandbox.level(), sandbox.degraded_reasons());
//! let bash = Bash::default().with_executor(Arc::new(sandbox));
//! # let _ = bash;
//! # Ok(())
//! # }
//! ```

mod frame;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use seshat_core_types::{Error, ErrorKind};
use seshat_tools_process::process::{
    ExecFuture, Executor, InputChannel, Outcome, ProcessCommand, ProcessOutput, Stream,
};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

/// The protocol version spoken.
pub const PROTOCOL_MAJOR: u64 = 1;
/// The minor version: the fields this client sends.
pub const PROTOCOL_MINOR: u64 = 4;
/// The first minor version whose sidecar takes input for a command.
const INPUT_MINOR: u64 = 2;
/// The first minor version whose sidecar takes other folders for a command to write.
const WRITABLE_MINOR: u64 = 3;
/// The first minor version whose sidecar lets a command out of the confinement of writes.
const UNCONFINED_MINOR: u64 = 4;
/// The most input one `stdin` frame carries.
const STDIN_FRAME_BYTES: usize = 1024 * 1024;

/// What the sidecar can enforce on this host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Level {
    /// Nothing: commands are refused.
    None,
    /// A part; [`Sandbox::degraded_reasons`] names what is missing.
    Degraded,
    /// Everything it knows.
    Full,
}

/// The identity commands run with (Windows; other backends ignore it).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Profile {
    /// An `AppContainer`: only the working directory, no network.
    Strict,
    /// A restricted low-integrity token: real project work (git, npm, dev servers), writes only in the working
    /// directory, `deny_read` folders unreadable. The capability SID must be kept by the host: taking the deny back
    /// later needs it.
    Project {
        /// The SID the token carries and the deny entries name.
        capability_sid: String,
        /// Folders it must not read.
        deny_read: Vec<PathBuf>,
    },
}

/// How to start the sidecar.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SandboxConfig {
    /// The `seshat-sandboxd` binary.
    pub program: PathBuf,
    /// Its arguments; none to serve on stdio.
    pub args: Vec<String>,
    /// The identity of the commands.
    pub profile: Profile,
    /// The lowest level accepted. Default: [`Level::Degraded`]; [`Level::None`] is never accepted.
    pub require: Level,
    /// Whether commands may use the network. Default: no.
    pub allow_network: bool,
    /// The longest the handshake may take (a first `deny_read` protection walks every file). Default: 30 s.
    pub handshake_timeout: Duration,
    /// How long past a command's timeout, or past a cancel, the sidecar may take to say it ended before it is
    /// killed. Default: 10 s.
    pub grace: Duration,
}

impl SandboxConfig {
    /// The sidecar at `program`, `strict` profile.
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            profile: Profile::Strict,
            require: Level::Degraded,
            allow_network: false,
            handshake_timeout: Duration::from_secs(30),
            grace: Duration::from_secs(10),
        }
    }

    /// Adds an argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Sets the profile.
    #[must_use]
    pub fn profile(mut self, profile: Profile) -> Self {
        self.profile = profile;
        self
    }

    /// Sets the lowest level accepted.
    #[must_use]
    pub fn require(mut self, level: Level) -> Self {
        self.require = level;
        self
    }

    /// Sets the grace.
    #[must_use]
    pub fn grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    /// Lets commands use the network.
    #[must_use]
    pub fn allow_network(mut self, allow: bool) -> Self {
        self.allow_network = allow;
        self
    }
}

/// A running sidecar, one command at a time. Dropping it kills the sidecar.
///
/// A command that keeps running (a language server: a command with an input channel and a long time limit) holds
/// its session for as long as it runs; [`Sandbox::session`] starts another one beside it.
pub struct Sandbox {
    config: SandboxConfig,
    minor: u64,
    stdin: Mutex<ChildStdin>,
    frames: Mutex<mpsc::Receiver<seshat_core_types::Result<Value>>>,
    child: Mutex<Child>,
    broken: AtomicBool,
    next_run: AtomicU64,
    allow_network: bool,
    grace: Duration,
    level: Level,
    capabilities: Vec<String>,
    degraded_reasons: Vec<String>,
    server_version: String,
}

impl std::fmt::Debug for Sandbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sandbox")
            .field("level", &self.level)
            .field("capabilities", &self.capabilities)
            .field("degraded_reasons", &self.degraded_reasons)
            .field("broken", &self.broken.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

fn unavailable(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unavailable, message)
}

impl Sandbox {
    /// Starts the sidecar and agrees on what it enforces.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unavailable`] when the sidecar cannot start or answer, speaks another major version, reports
    /// `none`, or a level below [`SandboxConfig::require`].
    pub async fn start(config: SandboxConfig) -> seshat_core_types::Result<Self> {
        let mut child = Command::new(&config.program)
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                unavailable(format!(
                    "the sandbox `{}` could not start: {error}",
                    config.program.display()
                ))
            })?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(unavailable("the sandbox has no stdin or stdout"));
        };
        // One reader for the whole life of the sidecar: a frame is never cut by a cancelled wait.
        let (sender, mut frames) = mpsc::channel(64);
        tokio::spawn(frame::read_all(stdout, sender));

        frame::write(&mut stdin, &hello(&config.profile)).await?;
        let ack = tokio::time::timeout(config.handshake_timeout, frames.recv())
            .await
            .map_err(|_| unavailable("the sandbox did not answer the handshake"))?
            .ok_or_else(|| unavailable("the sandbox stopped during the handshake"))??;
        if ack["type"] == "error" {
            return Err(unavailable(format!(
                "the sandbox refused the handshake: {} ({})",
                ack["error"]["message"].as_str().unwrap_or_default(),
                ack["error"]["code"].as_str().unwrap_or_default()
            )));
        }
        let ack = &ack["hello_ack"];
        let major = ack["protocol_major"].as_u64().unwrap_or_default();
        if major != PROTOCOL_MAJOR {
            return Err(unavailable(format!(
                "the sandbox speaks protocol {major}, this client {PROTOCOL_MAJOR}"
            )));
        }
        let strings = |field: &str| -> Vec<String> {
            ack[field]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        };
        let level = match ack["level"].as_str() {
            Some("full") => Level::Full,
            Some("degraded") => Level::Degraded,
            _ => Level::None,
        };
        let degraded_reasons = strings("degraded_reasons");
        if level == Level::None || level < config.require {
            return Err(unavailable(format!(
                "the sandbox enforces {} on this host, below what is required ({:?}){}",
                ack["level"].as_str().unwrap_or("nothing"),
                config.require.max(Level::Degraded),
                if degraded_reasons.is_empty() {
                    String::new()
                } else {
                    format!(": {}", degraded_reasons.join("; "))
                }
            )));
        }
        Ok(Self {
            minor: ack["protocol_minor"].as_u64().unwrap_or_default(),
            config: config.clone(),
            stdin: Mutex::new(stdin),
            frames: Mutex::new(frames),
            child: Mutex::new(child),
            broken: AtomicBool::new(false),
            next_run: AtomicU64::new(1),
            allow_network: config.allow_network,
            grace: config.grace,
            level,
            capabilities: strings("capabilities"),
            degraded_reasons,
            server_version: ack["server_version"].as_str().unwrap_or_default().to_owned(),
        })
    }

    /// Another session of the same sidecar with the same configuration: a session runs one command at a time, and a
    /// command that keeps running holds its own.
    ///
    /// # Errors
    ///
    /// As [`Sandbox::start`].
    pub async fn session(&self) -> seshat_core_types::Result<Self> {
        Self::start(self.config.clone()).await
    }

    /// The level the sidecar enforces: the one applied, not the one asked for.
    #[must_use]
    pub fn level(&self) -> Level {
        self.level
    }

    /// What it enforces (`fs_confine`, `network_deny`, `job_object`...).
    #[must_use]
    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    /// What it cannot enforce here, when the level is degraded.
    #[must_use]
    pub fn degraded_reasons(&self) -> &[String] {
        &self.degraded_reasons
    }

    /// The sidecar's version.
    #[must_use]
    pub fn server_version(&self) -> &str {
        &self.server_version
    }

    /// The `run` frame of `command`: its last argument is the script, the program and the others the shell.
    fn run_frame(&self, command: &ProcessCommand, run_id: &str, takes_input: bool) -> seshat_core_types::Result<Value> {
        let Some((script, shell_args)) = command.arguments().split_last() else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "a sandboxed command needs its script as its last argument",
            ));
        };
        let shell: Vec<String> = std::iter::once(command.program())
            .chain(shell_args.iter().map(std::ffi::OsString::as_os_str))
            .map(|part| part.to_string_lossy().into_owned())
            .collect();
        let env: serde_json::Map<String, Value> = command
            .environment()
            .into_iter()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, Value::String(value.into_string().ok()?))))
            .collect();
        let work_dir =
            std::path::absolute(command.working_dir()).unwrap_or_else(|_| command.working_dir().to_path_buf());
        let mut run = json!({"type": "run", "run": {
            "run_id": run_id,
            "command": script.to_string_lossy(),
            "shell": shell,
            "work_dir": work_dir.to_string_lossy(),
            "env": env,
            "allow_network": self.allow_network,
            "timeout_ms": u64::try_from(command.time_limit().as_millis()).unwrap_or(u64::MAX),
            "max_output_bytes": command.byte_limit(),
        }});
        // Only when there is input: a sidecar of 1.1 refuses the field.
        if takes_input {
            run["run"]["input"] = Value::Bool(true);
        }
        // Likewise for the folders, which a sidecar older than 1.3 refuses.
        let writable: Vec<String> = command
            .writable_folders()
            .iter()
            .map(|folder| std::path::absolute(folder).unwrap_or_else(|_| folder.clone()))
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect();
        if !writable.is_empty() {
            run["run"]["writable"] = json!(writable);
        }
        // A sidecar older than 1.4 refuses the field, and would confine the command.
        if command.is_unconfined() {
            run["run"]["unconfined"] = Value::Bool(true);
        }
        Ok(run)
    }

    /// Sends input for `run_id` in frames of at most 1 MiB, or the end of it (`None`).
    async fn send_input(&self, run_id: &str, bytes: Option<&[u8]>) -> std::io::Result<()> {
        let mut stdin = self.stdin.lock().await;
        let Some(bytes) = bytes else {
            let close = json!({"type": "close_stdin", "close_stdin": {"run_id": run_id}});
            return frame::write(&mut *stdin, &close).await.map_err(std::io::Error::other);
        };
        for piece in bytes.chunks(STDIN_FRAME_BYTES) {
            let frame = json!({"type": "stdin", "stdin": {"run_id": run_id, "data": STANDARD.encode(piece)}});
            frame::write(&mut *stdin, &frame).await.map_err(std::io::Error::other)?;
        }
        Ok(())
    }

    /// Kills the sidecar and refuses every later run.
    async fn give_up(&self, why: &str) -> Error {
        self.broken.store(true, Ordering::SeqCst);
        let _ = self.child.lock().await.start_kill();
        unavailable(format!("{why}; the sandbox was stopped, start a new one"))
    }

    /// Refuses what this sidecar's version does not take: it would run the command without it.
    fn takes(&self, command: &ProcessCommand) -> seshat_core_types::Result<()> {
        let needs = if command.is_unconfined() && self.minor < UNCONFINED_MINOR {
            Some(("lets no command out of its confinement", UNCONFINED_MINOR, "does"))
        } else if !command.writable_folders().is_empty() && self.minor < WRITABLE_MINOR {
            Some(("cannot be given other folders to write", WRITABLE_MINOR, "can"))
        } else {
            None
        };
        needs.map_or(Ok(()), |(lacks, minor, has)| {
            Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "this sandbox (protocol 1.{}) {lacks}; seshat-sandboxd of protocol 1.{minor} or later {has}",
                    self.minor
                ),
            ))
        })
    }

    /// Runs `command` in the sandbox: its last argument is the script, the program and the others the shell. Its
    /// output sink gets the chunks as they come. Its input (bytes given with `stdin`, or an input channel fed while it
    /// runs) reaches it through a sidecar of protocol 1.2 or later; the end of the channel ends its input. An older
    /// sidecar runs it without its channel (dropped, so a sender learns that nothing reads) and refuses bytes given.
    /// The folders it may also write ([`ProcessCommand::writable`]) need a sidecar of protocol 1.3 or later, and a
    /// command let out of the confinement of writes ([`ProcessCommand::unconfined`]) one of 1.4.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for a command with no argument, with input for a sidecar older than 1.2, with
    /// other folders to write for one older than 1.3, or let out for one older than 1.4,
    /// [`ErrorKind::Cancelled`], [`ErrorKind::Unavailable`] when the sandbox stopped or stops answering.
    pub async fn run(
        &self,
        command: &ProcessCommand,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<ProcessOutput> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(unavailable("the sandbox stopped; start a new one"));
        }
        let given = command.input().map(<[u8]>::to_vec);
        let fed = self.minor >= INPUT_MINOR;
        if given.is_some() && !fed {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "this sandbox (protocol 1.{}) takes no input for a command; seshat-sandboxd of protocol                      1.{INPUT_MINOR} or later does",
                    self.minor
                ),
            ));
        }
        self.takes(command)?;
        // An input channel reaches a sidecar that takes input; an older one runs the command without it, and the
        // channel is dropped so that a sender learns that nothing reads.
        let mut channel = command.input_stream().and_then(InputChannel::take).filter(|_| fed);
        let takes_input = given.is_some() || channel.is_some();
        let run_id = format!("r{}", self.next_run.fetch_add(1, Ordering::Relaxed));
        let run = self.run_frame(command, &run_id, takes_input)?;
        let timeout = command.time_limit();

        // One run at a time: the frames of this run are the only ones read while it lasts.
        let mut frames = self.frames.lock().await;
        if frame::write(&mut *self.stdin.lock().await, &run).await.is_err() {
            return Err(self.give_up("the sandbox could not be reached").await);
        }
        if let Some(bytes) = &given {
            // Bytes given up front: sent, then the end of the input, unless a channel follows them.
            if self.send_input(&run_id, Some(bytes)).await.is_err()
                || (channel.is_none() && self.send_input(&run_id, None).await.is_err())
            {
                return Err(self.give_up("the sandbox could not be reached").await);
            }
        }
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let deadline = tokio::time::sleep(timeout + self.grace);
        tokio::pin!(deadline);
        let mut cancelled = false;
        loop {
            let message = tokio::select! {
                message = frames.recv() => message,
                piece = async { channel.as_mut()?.recv().await }, if channel.is_some() => {
                    // A piece of input, or the end of it once every sender is gone.
                    if piece.is_none() {
                        channel = None;
                    }
                    if self.send_input(&run_id, piece.as_deref()).await.is_err() {
                        return Err(self.give_up("the sandbox could not be reached").await);
                    }
                    continue;
                }
                () = cancel.cancelled(), if !cancelled => {
                    cancelled = true;
                    let stop = json!({"type": "cancel", "cancel": {"run_id": run_id}});
                    if frame::write(&mut *self.stdin.lock().await, &stop).await.is_err() {
                        return Err(self.give_up("the sandbox could not be reached").await);
                    }
                    // The sidecar kills the tree, then says `exit`.
                    deadline.as_mut().reset(tokio::time::Instant::now() + self.grace);
                    continue;
                }
                () = &mut deadline => return Err(self.give_up("the sandbox did not say the command ended").await),
            };
            let message = match message {
                Some(Ok(message)) => message,
                Some(Err(error)) => return Err(self.give_up(error.message()).await),
                None => return Err(self.give_up("the sandbox stopped").await),
            };
            match message["type"].as_str() {
                Some("chunk") if message["chunk"]["run_id"] == run_id.as_str() => {
                    take_chunk(&message["chunk"], command, &mut stdout, &mut stderr);
                }
                Some("exit") if message["exit"]["run_id"] == run_id.as_str() => {
                    if cancelled {
                        return Err(Error::cancelled());
                    }
                    return Ok(output(&message["exit"], &stdout, &stderr));
                }
                Some("error") => {
                    let error = &message["error"];
                    return Err(unavailable(format!(
                        "the sandbox refused the command: {} ({})",
                        error["message"].as_str().unwrap_or_default(),
                        error["code"].as_str().unwrap_or_default()
                    )));
                }
                _ => {}
            }
        }
    }
}

impl Executor for Sandbox {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(self.run(command, cancel))
    }
}

/// Sessions of one sandbox, side by side. A session runs one command at a time, so a command takes one that is free,
/// or starts another, up to a bound; past it, a command waits its turn, and can be cancelled meanwhile. A session that
/// broke is not used again.
pub struct Sandboxes {
    config: SandboxConfig,
    free: std::sync::Mutex<Vec<Sandbox>>,
    turns: Semaphore,
}

impl std::fmt::Debug for Sandboxes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sandboxes")
            .field("free", &self.free().len())
            .field("turns", &self.turns.available_permits())
            .finish_non_exhaustive()
    }
}

impl Sandboxes {
    /// Sessions like `first`, which is the first of them, at most `bound` running at once (one at least).
    #[must_use]
    pub fn new(first: Sandbox, bound: usize) -> Self {
        Self {
            config: first.config.clone(),
            free: std::sync::Mutex::new(vec![first]),
            turns: Semaphore::new(bound.max(1)),
        }
    }

    fn free(&self) -> std::sync::MutexGuard<'_, Vec<Sandbox>> {
        // Only pushes and pops happen under the lock: what a panic left is whole.
        self.free.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A free session whose sidecar still runs, else a new one.
    async fn session(&self) -> seshat_core_types::Result<Sandbox> {
        loop {
            let Some(session) = self.free().pop() else {
                return Sandbox::start(self.config.clone()).await;
            };
            // One that stopped while it waited is dropped: nothing was sent to it.
            if matches!(session.child.lock().await.try_wait(), Ok(None)) {
                return Ok(session);
            }
        }
    }

    /// Runs `command` as [`Sandbox::run`] does, in a session no other command uses meanwhile. A run that is given up
    /// (its future dropped) takes its session with it, and so ends the command.
    ///
    /// # Errors
    ///
    /// As [`Sandbox::start`] and [`Sandbox::run`].
    pub async fn run(
        &self,
        command: &ProcessCommand,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<ProcessOutput> {
        let _turn = tokio::select! {
            turn = self.turns.acquire() => turn.map_err(|_| unavailable("the sandbox is closed"))?,
            () = cancel.cancelled() => return Err(Error::cancelled()),
        };
        let session = tokio::select! {
            session = self.session() => session?,
            () = cancel.cancelled() => return Err(Error::cancelled()),
        };
        let output = session.run(command, cancel).await;
        if !session.broken.load(Ordering::SeqCst) {
            self.free().push(session);
        }
        output
    }
}

impl Executor for Sandboxes {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(self.run(command, cancel))
    }
}

/// Keeps a `chunk` frame's bytes, and hands them to the command's output sink if it has one.
fn take_chunk(chunk: &Value, command: &ProcessCommand, stdout: &mut Vec<u8>, stderr: &mut Vec<u8>) {
    let bytes = STANDARD
        .decode(chunk["data"].as_str().unwrap_or_default())
        .unwrap_or_default();
    let (stream, kept) = if chunk["stream"] == "stderr" {
        (Stream::Stderr, stderr)
    } else {
        (Stream::Stdout, stdout)
    };
    if let Some(sink) = command.output_sink() {
        sink.send(stream, &bytes);
    }
    kept.extend_from_slice(&bytes);
}

/// The first frame: the protocol and the profile.
fn hello(profile: &Profile) -> Value {
    let (name, capability_sid, deny_read) = match profile {
        Profile::Strict => ("strict", String::new(), Vec::new()),
        Profile::Project {
            capability_sid,
            deny_read,
        } => (
            "project",
            capability_sid.clone(),
            deny_read
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        ),
    };
    json!({"type": "hello", "hello": {
            "protocol_major": PROTOCOL_MAJOR,
            "protocol_minor": PROTOCOL_MINOR,
            "client_version": concat!("seshat-runtime-rs/", env!("CARGO_PKG_VERSION")),
            "profile": name,
            "capability_sid": capability_sid,
            "deny_read": deny_read,
    }})
}

/// The output of an `exit` frame, with what was cut announced.
fn output(exit: &Value, stdout: &[u8], stderr: &[u8]) -> ProcessOutput {
    let text = |bytes: &[u8], total: &Value| -> (String, u64) {
        let mut text = String::from_utf8_lossy(bytes).into_owned();
        let omitted = total.as_u64().unwrap_or_default().saturating_sub(bytes.len() as u64);
        if omitted > 0 {
            // Writing to a `String` cannot fail.
            let _ = write!(text, "\n[... {omitted} bytes omitted ...]\n");
        }
        (text, omitted)
    };
    let outcome = if exit["timed_out"] == true {
        Outcome::TimedOut
    } else {
        Outcome::Exited {
            code: exit["exit_code"].as_i64().and_then(|code| i32::try_from(code).ok()),
        }
    };
    let (out, out_omitted) = text(stdout, &exit["stdout_bytes"]);
    let (err, err_omitted) = text(stderr, &exit["stderr_bytes"]);
    let mut output = ProcessOutput::new(outcome, out, err);
    output.stdout_omitted = out_omitted;
    output.stderr_omitted = err_omitted;
    output.violations = exit["violations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    output
}
