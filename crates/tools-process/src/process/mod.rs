//! The one place tools run commands (feature `process`).
//!
//! A command is a program and argv arguments, never a shell string. It runs in a given directory with an environment
//! built from an allow-list, under a timeout, with each output stream capped, and with its whole process tree killed
//! when it is cancelled, times out, or ends (so nothing it started outlives the call).
//!
//! ```no_run
//! use seshat_agent_tools::CancellationToken;
//! use seshat_tools_process::process::{Outcome, ProcessCommand, run};
//!
//! # async fn example() -> seshat_core_types::Result<()> {
//! let command = ProcessCommand::new("git", ".").args(["status", "--short"]);
//! let output = run(&command, &CancellationToken::new()).await?;
//! if output.outcome == (Outcome::Exited { code: Some(0) }) {
//!     println!("{}", output.stdout);
//! }
//! # Ok(())
//! # }
//! ```

mod capture;
mod executor;

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use seshat_core_types::{Error, ErrorKind};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use capture::Capture;

pub use executor::{ExecFuture, Executor, HostExecutor};

/// The folders commands may write besides their working directory, asked each time a command starts: what a person
/// allowed so far. An executor that confines nothing ignores them.
#[derive(Clone)]
pub struct Writable(Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>);

impl Writable {
    /// The folders `folders` answers.
    #[must_use]
    pub fn new(folders: impl Fn() -> Vec<PathBuf> + Send + Sync + 'static) -> Self {
        Self(Arc::new(folders))
    }

    /// The folders now.
    #[must_use]
    pub fn folders(&self) -> Vec<PathBuf> {
        (self.0)()
    }
}

impl std::fmt::Debug for Writable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Writable")
    }
}

/// The host variables a command gets unless [`ProcessCommand::inherit_env`] says otherwise: what programs need to
/// find themselves, their home, their temporary directory and their language, and nothing that usually holds a secret.
pub const DEFAULT_INHERITED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "TZ",
    // Windows.
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "TEMP",
    "TMP",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
];

/// The script of [`guarded`]: a watcher that ends the program when its parent is gone, then the program takes the
/// shell's place (`exec`), so it keeps its process id, its exit status and its pipes.
///
/// The watcher polls: `kill -0` asks whether the parent (the process id this process passes as the first argument, not
/// `$PPID`: a parent killed before the shell reads it would leave the init process there) and the program (`$$`, the
/// same process id after `exec`) still exist, once a second. It stops when the program ends on its own.
#[cfg(unix)]
const GUARD: &str = r#"parent=$1; me=$$; program=$2; shift 2
( while kill -0 "$parent" 2>/dev/null && kill -0 "$me" 2>/dev/null; do sleep 1; done
  kill -0 "$me" 2>/dev/null && kill -9 "$me" 2>/dev/null ) </dev/null >/dev/null 2>&1 &
exec "$program" "$@""#;

/// `program` started so that it does not outlive this process, even when this process is killed outright (a crash or
/// `SIGKILL`: no destructor runs, so nothing here can stop it).
///
/// Windows needs nothing: the job object the callers put the program in ends with this process. On Unix the program
/// is started by a shell that leaves a watcher behind and becomes the program (`exec`): about a second after this
/// process is gone the watcher kills it. Arguments are added to the returned command as usual and reach the program
/// as they are (the shell is given them as its own arguments, never as text to read).
///
/// For a long-lived program a host starts and owns: a model server, a headless browser. Not for the commands tools run
/// (those are [`run`]'s, which kills their whole tree).
#[must_use]
pub fn guarded(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[cfg(unix)]
    {
        // A program that is not there fails to start, as it would without the guard (callers tell "not found" from
        // other failures), instead of a shell that ends with status 127.
        if !found_on_path(program.as_ref()) {
            return std::process::Command::new(program);
        }
        let mut command = std::process::Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(GUARD)
            .arg("sh")
            .arg(std::process::id().to_string())
            .arg(program);
        command
    }
    #[cfg(not(unix))]
    {
        std::process::Command::new(program)
    }
}

/// Whether `program` is a file the system would start: a path as it is, a bare name on the `PATH`.
#[cfg(unix)]
fn found_on_path(program: &std::ffi::OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::PermissionsExt as _;
    let runs = |path: &std::path::Path| {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if program.as_bytes().contains(&b'/') {
        return runs(std::path::Path::new(program));
    }
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| runs(&dir.join(program))))
}

/// How long the pipes are still read after the process tree ended: a process outside the tree may hold them open.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// One of a command's output streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// Called with each piece of output as the command writes it, before the limits apply: what a background job reads.
#[derive(Clone)]
pub struct OutputSink(Arc<SinkFn>);

/// What an [`OutputSink`] calls.
type SinkFn = dyn Fn(Stream, &[u8]) + Send + Sync;

impl OutputSink {
    /// A sink calling `f`. It runs on the task that reads the pipes, so it must not block.
    pub fn new(f: impl Fn(Stream, &[u8]) + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// Hands `bytes` of `stream` to the sink.
    pub fn send(&self, stream: Stream, bytes: &[u8]) {
        (self.0)(stream, bytes);
    }
}

impl std::fmt::Debug for OutputSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OutputSink")
    }
}

/// Input given to a command while it runs: what [`InputSender`] sends reaches its stdin, and the pipe closes when
/// every sender is gone. An executor that cannot pass input takes the receiving end and drops it, so a sender then
/// sees that nothing reads.
#[derive(Clone, Debug)]
pub struct InputChannel(Arc<Mutex<InputSlot>>);

/// The receiving end, until an executor takes it.
type InputSlot = Option<mpsc::Receiver<Vec<u8>>>;

/// The sending end of an [`InputChannel`].
pub type InputSender = mpsc::Sender<Vec<u8>>;

impl InputChannel {
    /// A channel holding up to `pending` pieces not yet written.
    #[must_use]
    pub fn new(pending: usize) -> (InputSender, Self) {
        let (sender, receiver) = mpsc::channel(pending.max(1));
        (sender, Self(Arc::new(Mutex::new(Some(receiver)))))
    }

    /// The receiving end, once: the executor that runs the command takes it.
    #[must_use]
    pub fn take(&self) -> Option<mpsc::Receiver<Vec<u8>>> {
        self.0.lock().ok()?.take()
    }
}

/// A command to run: a program, argv arguments, a working directory, an environment, limits.
#[derive(Clone, Debug)]
pub struct ProcessCommand {
    program: OsString,
    args: Vec<OsString>,
    working_dir: PathBuf,
    env: Vec<(OsString, OsString)>,
    inherited: Vec<String>,
    stdin: Option<Vec<u8>>,
    input: Option<InputChannel>,
    sink: Option<OutputSink>,
    timeout: Duration,
    output_limit: usize,
    writable: Vec<PathBuf>,
    unconfined: bool,
}

impl ProcessCommand {
    /// Runs `program` in `working_dir`, with no argument, the default inherited variables, no input, a 2 minute
    /// timeout and 64 KiB kept per output stream.
    #[must_use]
    pub fn new(program: impl Into<OsString>, working_dir: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            working_dir: working_dir.into(),
            env: Vec::new(),
            inherited: DEFAULT_INHERITED_ENV.iter().map(|name| (*name).to_owned()).collect(),
            stdin: None,
            input: None,
            sink: None,
            timeout: Duration::from_mins(2),
            output_limit: 64 * 1024,
            writable: Vec::new(),
            unconfined: false,
        }
    }

    /// Lets it out of an executor's confinement of writes, for this run: what a person approved. What an executor
    /// keeps unreadable stays refused. An executor that confines nothing is not concerned.
    #[must_use]
    pub fn unconfined(mut self) -> Self {
        self.unconfined = true;
        self
    }

    /// Whether it is let out of the confinement of writes.
    #[must_use]
    pub fn is_unconfined(&self) -> bool {
        self.unconfined
    }

    /// Sets the folders it may write besides its working directory, for an executor that confines commands.
    #[must_use]
    pub fn writable(mut self, folders: impl IntoIterator<Item = impl Into<PathBuf>>) -> Self {
        self.writable = folders.into_iter().map(Into::into).collect();
        self
    }

    /// The folders it may write besides its working directory.
    #[must_use]
    pub fn writable_folders(&self) -> &[PathBuf] {
        &self.writable
    }

    /// Adds one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds arguments.
    #[must_use]
    pub fn args(mut self, args: impl IntoIterator<Item = impl Into<OsString>>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Sets a variable for the command, over any inherited one.
    #[must_use]
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// Replaces the names of the host variables the command inherits. An empty list gives a clean environment.
    #[must_use]
    pub fn inherit_env(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.inherited = names.into_iter().map(Into::into).collect();
        self
    }

    /// Writes `input` to the command's standard input, then closes it. Without it, the input is empty.
    #[must_use]
    pub fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    /// Gives the command input while it runs, after the bytes of [`ProcessCommand::stdin`] if any.
    #[must_use]
    pub fn input_channel(mut self, channel: InputChannel) -> Self {
        self.input = Some(channel);
        self
    }

    /// Hands each piece of output to `sink` as it comes.
    #[must_use]
    pub fn on_output(mut self, sink: OutputSink) -> Self {
        self.sink = Some(sink);
        self
    }

    /// The input given while it runs, if any.
    #[must_use]
    pub fn input_stream(&self) -> Option<&InputChannel> {
        self.input.as_ref()
    }

    /// Where its output goes as it comes, if anywhere.
    #[must_use]
    pub fn output_sink(&self) -> Option<&OutputSink> {
        self.sink.as_ref()
    }

    /// Sets the longest the command may run.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets the bytes kept per output stream: the first half and the last half.
    #[must_use]
    pub fn output_limit(mut self, bytes: usize) -> Self {
        self.output_limit = bytes;
        self
    }

    /// The program.
    #[must_use]
    pub fn program(&self) -> &OsStr {
        &self.program
    }

    /// The arguments.
    #[must_use]
    pub fn arguments(&self) -> &[OsString] {
        &self.args
    }

    /// The working directory.
    #[must_use]
    pub fn working_dir(&self) -> &std::path::Path {
        &self.working_dir
    }

    /// The input written to standard input, if any.
    #[must_use]
    pub fn input(&self) -> Option<&[u8]> {
        self.stdin.as_deref()
    }

    /// The longest the command may run.
    #[must_use]
    pub fn time_limit(&self) -> Duration {
        self.timeout
    }

    /// The bytes kept per output stream.
    #[must_use]
    pub fn byte_limit(&self) -> usize {
        self.output_limit
    }

    /// The variables set with [`ProcessCommand::env`] only: no host variable. What an executor that is not the host (a
    /// container) hands to the program, since the host's own values mean nothing there.
    #[must_use]
    pub fn explicit_environment(&self) -> &[(OsString, OsString)] {
        &self.env
    }

    /// The environment the command gets: the allow-listed host variables, then the ones set with
    /// [`ProcessCommand::env`].
    #[must_use]
    pub fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment: Vec<(OsString, OsString)> =
            std::env::vars_os().filter(|(name, _)| self.inherits(name)).collect();
        environment.extend(self.env.iter().cloned());
        environment
    }

    fn inherits(&self, name: &OsStr) -> bool {
        let Some(name) = name.to_str() else { return false };
        // Variable names are compared without case on Windows, as the system does.
        self.inherited.iter().any(|allowed| {
            if cfg!(windows) {
                allowed.eq_ignore_ascii_case(name)
            } else {
                allowed == name
            }
        })
    }
}

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// It exited by itself. `code` is `None` when a signal ended it (Unix).
    Exited {
        /// The exit code.
        code: Option<i32>,
    },
    /// It ran past its timeout and its tree was killed.
    TimedOut,
}

/// What a command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProcessOutput {
    /// How it ended.
    pub outcome: Outcome,
    /// Its standard output, within the limit, with a marker where bytes were dropped.
    pub stdout: String,
    /// Its standard error, the same way.
    pub stderr: String,
    /// Bytes of standard output that were dropped.
    pub stdout_omitted: u64,
    /// Bytes of standard error that were dropped.
    pub stderr_omitted: u64,
    /// What a sandbox refused while the command ran (a write, a connection), as it reported it. Always empty on the
    /// host.
    pub violations: Vec<String>,
}

impl ProcessOutput {
    /// An output, for an [`Executor`] other than the host.
    #[must_use]
    pub fn new(outcome: Outcome, stdout: String, stderr: String) -> Self {
        Self {
            outcome,
            stdout,
            stderr,
            stdout_omitted: 0,
            stderr_omitted: 0,
            violations: Vec::new(),
        }
    }

    /// Whether it exited by itself with code 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.outcome == Outcome::Exited { code: Some(0) }
    }
}

/// Owns the started tree, and kills it when dropped: when the call's future is dropped (a cancelled tool), nothing
/// keeps running.
struct Tree(Box<dyn ChildWrapper>);

impl Drop for Tree {
    fn drop(&mut self) {
        // Errors mean there was nothing left to kill.
        let _ = self.0.start_kill();
    }
}

/// Runs `command` to its end.
///
/// A non-zero exit and a timeout are outcomes, not errors.
///
/// # Errors
///
/// An [`ErrorKind::Tool`] error when the program cannot be started (not found, not executable, bad directory), and
/// [`Error::cancelled`] when `cancel` fires; in both cases nothing of the command is left running.
pub async fn run(command: &ProcessCommand, cancel: &CancellationToken) -> seshat_core_types::Result<ProcessOutput> {
    let mut tree = spawn(command)?;
    let stdin = tree.0.stdin().take();
    let stdout = tree.0.stdout().take();
    let stderr = tree.0.stderr().take();
    let input = command.stdin.clone();
    let channel = command.input.as_ref().and_then(InputChannel::take);
    let sink = command.sink.as_ref();

    let mut out = Capture::new(command.output_limit);
    let mut err = Capture::new(command.output_limit);
    let ended = {
        // Fed apart from the pumps: input given while it runs may never end, and must not hold the last output back.
        let feeding = feed(stdin, input, channel);
        tokio::pin!(feeding);
        let mut fed = false;
        let pumps = async {
            tokio::join!(
                pump(stdout, &mut out, sink, Stream::Stdout),
                pump(stderr, &mut err, sink, Stream::Stderr)
            );
        };
        tokio::pin!(pumps);
        let deadline = tokio::time::sleep(command.timeout);
        tokio::pin!(deadline);
        let mut pumped = false;
        let ended = loop {
            tokio::select! {
                () = &mut feeding, if !fed => fed = true,
                () = &mut pumps, if !pumped => pumped = true,
                status = tree.0.wait() => break Ended::Exited(status),
                () = &mut deadline => break Ended::TimedOut,
                () = cancel.cancelled() => break Ended::Cancelled,
            }
        };
        // Whatever the command left running goes too; then the pipes close and the last bytes can be read.
        let _ = tree.0.start_kill();
        if !matches!(ended, Ended::Exited(_)) {
            let _ = tokio::time::timeout(PIPE_GRACE, tree.0.wait()).await;
        }
        if !pumped {
            let _ = tokio::time::timeout(PIPE_GRACE, &mut pumps).await;
        }
        ended
    };
    drop(tree);

    let outcome = match ended {
        Ended::Exited(Ok(status)) => Outcome::Exited { code: status.code() },
        Ended::Exited(Err(error)) => {
            return Err(Error::new(ErrorKind::Tool, "waiting for the command failed").with_source(error));
        }
        Ended::TimedOut => Outcome::TimedOut,
        Ended::Cancelled => return Err(Error::cancelled()),
    };
    let (stdout, stdout_omitted) = out.into_text();
    let (stderr, stderr_omitted) = err.into_text();
    Ok(ProcessOutput {
        outcome,
        stdout,
        stderr,
        stdout_omitted,
        stderr_omitted,
        violations: Vec::new(),
    })
}

enum Ended {
    Exited(std::io::Result<std::process::ExitStatus>),
    TimedOut,
    Cancelled,
}

fn spawn(command: &ProcessCommand) -> seshat_core_types::Result<Tree> {
    let mut inner = tokio::process::Command::new(&command.program);
    inner
        .args(&command.args)
        .current_dir(&command.working_dir)
        .env_clear()
        .envs(command.environment())
        .stdin(if command.stdin.is_some() || command.input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut wrapped = CommandWrap::from(inner);
    wrapped.wrap(KillOnDrop);
    #[cfg(windows)]
    {
        use process_wrap::tokio::{CreationFlags, JobObject};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        wrapped.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
    }
    #[cfg(unix)]
    {
        use process_wrap::tokio::ProcessGroup;
        wrapped.wrap(ProcessGroup::leader());
    }
    let child = wrapped.spawn().map_err(|error| {
        let program = command.program.to_string_lossy();
        Error::new(ErrorKind::Tool, format!("`{program}` could not be started: {error}")).with_source(error)
    })?;
    Ok(Tree(child))
}

/// Writes the input, then what the channel sends, then closes the pipe so the command sees its end.
async fn feed(
    stdin: Option<tokio::process::ChildStdin>,
    input: Option<Vec<u8>>,
    channel: Option<mpsc::Receiver<Vec<u8>>>,
) {
    let Some(mut stdin) = stdin else { return };
    // A command that exits without reading its input closes the pipe: not an error of the run.
    if let Some(input) = input
        && stdin.write_all(&input).await.is_err()
    {
        return;
    }
    if let Some(mut channel) = channel {
        while let Some(piece) = channel.recv().await {
            if stdin.write_all(&piece).await.is_err() || stdin.flush().await.is_err() {
                return;
            }
        }
    }
    let _ = stdin.shutdown().await;
}

async fn pump(stream: Option<impl AsyncRead + Unpin>, capture: &mut Capture, sink: Option<&OutputSink>, which: Stream) {
    let Some(mut stream) = stream else { return };
    let mut buffer = vec![0u8; 8 * 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => {
                if let Some(sink) = sink {
                    sink.send(which, &buffer[..read]);
                }
                capture.push(&buffer[..read]);
            }
        }
    }
}
