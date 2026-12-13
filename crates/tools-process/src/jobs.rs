//! Background commands (feature `shell`): started by the shell tools with `run_in_background`, then read
//! (`job_output`), given input (`write_stdin`) and stopped (`job_kill`).
//!
//! A job is an ordinary [`Executor::execute`] awaited by a task, so a sandbox applies to it as to any command. Jobs
//! are bounded in number, lifetime and kept output; they outlive a turn, not the [`Jobs`] that started them: when the
//! last clone goes, every job is stopped with its tree.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_core_types::ErrorKind;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::process::Capture;
use crate::process::{Executor, HostExecutor, InputChannel, InputSender, Outcome, OutputSink, ProcessCommand};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};

/// The most bytes one read returns: its start and its end, the middle announced as left out.
pub const READ_LIMIT: usize = 32 * 1024;
/// The longest `job_output` may wait.
pub const MAX_OUTPUT_WAIT: Duration = Duration::from_mins(1);
/// The longest `write_stdin` may wait.
pub const MAX_INPUT_WAIT: Duration = Duration::from_secs(30);
/// How long `job_kill` waits for the job to say it ended.
const KILL_WAIT: Duration = Duration::from_secs(5);

/// The future an [`ExecutorStart`] returns.
pub type ExecutorFuture = Pin<Box<dyn Future<Output = seshat_core_types::Result<Arc<dyn Executor>>> + Send>>;

/// Gives the executor of one job: the host, or a new sandbox each time (a sandbox runs one command at a time, and a
/// job may run for an hour).
pub type ExecutorStart = Arc<dyn Fn() -> ExecutorFuture + Send + Sync>;

/// How many jobs, how long, how much output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JobLimits {
    /// Jobs running at once. Default: 8.
    pub running: usize,
    /// Jobs known at once, ended ones included; the oldest ended ones go first. Default: 32.
    pub kept: usize,
    /// The longest a job runs before its tree is stopped. Default: 1 hour.
    pub lifetime: Duration,
    /// The output kept per job: the oldest bytes go first. Default: 1 MiB.
    pub output_bytes: usize,
}

impl Default for JobLimits {
    fn default() -> Self {
        Self {
            running: 8,
            kept: 32,
            lifetime: Duration::from_hours(1),
            output_bytes: 1024 * 1024,
        }
    }
}

impl JobLimits {
    /// Sets the jobs running at once.
    #[must_use]
    pub fn running(mut self, jobs: usize) -> Self {
        self.running = jobs;
        self
    }

    /// Sets the jobs known at once.
    #[must_use]
    pub fn kept(mut self, jobs: usize) -> Self {
        self.kept = jobs;
        self
    }

    /// Sets the longest a job runs.
    #[must_use]
    pub fn lifetime(mut self, lifetime: Duration) -> Self {
        self.lifetime = lifetime;
        self
    }

    /// Sets the output kept per job.
    #[must_use]
    pub fn output_bytes(mut self, bytes: usize) -> Self {
        self.output_bytes = bytes;
        self
    }
}

/// Where a job is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JobState {
    /// Still running.
    Running,
    /// It exited by itself; `code` is `None` when a signal ended it.
    Exited {
        /// The exit code.
        code: Option<i32>,
    },
    /// Stopped by `job_kill`, or because its [`Jobs`] went.
    Killed,
    /// Stopped at the end of its lifetime.
    OutlivedLifetime,
    /// It could not run.
    Failed(String),
}

/// What a read of a job gives.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JobRead {
    /// The job.
    pub id: String,
    /// Where it is.
    pub state: JobState,
    /// Its output not read before (or all that is kept, when asked from the start), within [`READ_LIMIT`].
    pub output: String,
    /// Bytes that went before they were read: the job keeps only its last [`JobLimits::output_bytes`].
    pub dropped: u64,
    /// How long it has run, or ran.
    pub elapsed: Duration,
}

/// The kept output of a job: the last `limit` bytes, and how far it was read.
struct Buffer {
    bytes: std::collections::VecDeque<u8>,
    /// The offset of `bytes[0]` in the whole output.
    start: u64,
    /// The offset read up to.
    read: u64,
    limit: usize,
}

impl Buffer {
    fn push(&mut self, data: &[u8]) {
        self.bytes.extend(data);
        let excess = self.bytes.len().saturating_sub(self.limit);
        if excess > 0 {
            self.bytes.drain(..excess);
            self.start += excess as u64;
        }
    }

    /// The bytes not read yet (all kept ones with `from_start`), and how many went unread. An unfinished UTF-8
    /// character at the end stays for the next read, unless the job ended.
    fn take(&mut self, from_start: bool, ended: bool) -> (Vec<u8>, u64) {
        let from = if from_start {
            self.start
        } else {
            self.read.max(self.start)
        };
        let dropped = if from_start { 0 } else { from - self.read };
        // `from` is within the kept bytes: `start <= from <= start + len`.
        let skip = usize::try_from(from - self.start)
            .unwrap_or(usize::MAX)
            .min(self.bytes.len());
        let mut taken: Vec<u8> = self.bytes.iter().skip(skip).copied().collect();
        if !ended
            && let Err(error) = std::str::from_utf8(&taken)
            && error.error_len().is_none()
        {
            taken.truncate(error.valid_up_to());
        }
        self.read = from + taken.len() as u64;
        (taken, dropped)
    }
}

struct Status {
    state: JobState,
    ended: Option<Instant>,
}

struct Job {
    id: String,
    label: String,
    started: Instant,
    cancel: CancellationToken,
    input: Mutex<Option<InputSender>>,
    output: Mutex<Buffer>,
    status: Mutex<Status>,
    changed: Notify,
}

/// A lock that still works after a panic elsewhere: the data is plain and stays consistent.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Job {
    fn push(&self, bytes: &[u8]) {
        lock(&self.output).push(bytes);
        self.changed.notify_waiters();
    }

    fn finish(&self, state: JobState) {
        *lock(&self.input) = None;
        {
            let mut status = lock(&self.status);
            status.state = state;
            status.ended = Some(Instant::now());
        }
        self.changed.notify_waiters();
    }

    fn state(&self) -> JobState {
        lock(&self.status).state.clone()
    }

    fn running(&self) -> bool {
        lock(&self.status).state == JobState::Running
    }

    fn elapsed(&self) -> Duration {
        let ended = lock(&self.status).ended;
        ended.unwrap_or_else(Instant::now).duration_since(self.started)
    }

    /// Reads what is new, waiting up to `wait` for the job to end or for its new output to end like a prompt.
    async fn read(&self, from_start: bool, wait: Duration, cancel: &CancellationToken) -> JobRead {
        let deadline = Instant::now() + wait;
        let mut kept = Capture::new(READ_LIMIT);
        let mut tail: Vec<u8> = Vec::new();
        let mut dropped = 0;
        let mut first = true;
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let ended = !self.running();
            let (bytes, lost) = lock(&self.output).take(from_start && first, ended);
            first = false;
            dropped += lost;
            kept.push(&bytes);
            tail.extend_from_slice(&bytes);
            let excess = tail.len().saturating_sub(PROMPT_WINDOW);
            tail.drain(..excess);
            if ended || (!tail.is_empty() && looks_like_prompt(&String::from_utf8_lossy(&tail))) {
                break;
            }
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep_until(deadline) => break,
                () = cancel.cancelled() => break,
            }
        }
        JobRead {
            id: self.id.clone(),
            state: self.state(),
            output: kept.into_text().0,
            dropped,
            elapsed: self.elapsed(),
        }
    }

    /// Waits up to `wait` for the job to end.
    async fn ended(&self, wait: Duration) {
        let deadline = Instant::now() + wait;
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.running() {
                return;
            }
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep_until(deadline) => return,
            }
        }
    }
}

/// How much of the end of the output is looked at for a prompt.
const PROMPT_WINDOW: usize = 200;

/// Whether `output` ends like a program waiting for input: a REPL prompt, a shell prompt, a question. Only its end
/// counts, so a prompt-like string inside the output does not.
#[must_use]
pub fn looks_like_prompt(output: &str) -> bool {
    const ENDINGS: &[&str] = &[">>>", ">", "$", "#", "?", "]:", "(gdb)", "[y/n]", "(y/n)"];
    let tail = output.trim_end();
    if tail.is_empty() {
        return false;
    }
    let line = tail.rsplit('\n').next().unwrap_or(tail).to_ascii_lowercase();
    ENDINGS.iter().any(|ending| line.ends_with(ending))
        || (line.ends_with(':') && (line.contains("password") || line.contains("passphrase")))
}

struct Inner {
    start: ExecutorStart,
    limits: JobLimits,
    next: AtomicU64,
    jobs: Mutex<BTreeMap<u64, Arc<Job>>>,
    stop: CancellationToken,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// The background jobs of a host, shared by the shell tools and the job tools. Cloning shares them.
#[derive(Clone)]
pub struct Jobs(Arc<Inner>);

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("limits", &self.0.limits)
            .field("known", &lock(&self.0.jobs).len())
            .finish_non_exhaustive()
    }
}

impl Jobs {
    /// Jobs whose executors `start` gives, one per job, within `limits`.
    #[must_use]
    pub fn new(start: ExecutorStart, limits: JobLimits) -> Self {
        Self(Arc::new(Inner {
            start,
            limits,
            next: AtomicU64::new(1),
            jobs: Mutex::new(BTreeMap::new()),
            stop: CancellationToken::new(),
        }))
    }

    /// Jobs run on the host.
    #[must_use]
    pub fn on_host(limits: JobLimits) -> Self {
        Self::sharing(Arc::new(HostExecutor), limits)
    }

    /// Jobs all run through `executor`, which must take several commands at once.
    #[must_use]
    pub fn sharing(executor: Arc<dyn Executor>, limits: JobLimits) -> Self {
        Self::new(
            Arc::new(move || {
                let executor = Arc::clone(&executor);
                Box::pin(async move { Ok(executor) })
            }),
            limits,
        )
    }

    /// The limits.
    #[must_use]
    pub fn limits(&self) -> JobLimits {
        self.0.limits
    }

    /// Registers `job_output`, `write_stdin` and `job_kill` for these jobs.
    ///
    /// # Errors
    ///
    /// A name already taken in `registry`.
    pub fn register(&self, registry: &mut ToolRegistry) -> seshat_core_types::Result<()> {
        registry.register_typed(JobOutput(self.clone()))?;
        registry.register_typed(WriteStdin(self.clone()))?;
        registry.register_typed(JobKill(self.clone()))?;
        registry.register_typed(Monitor(self.clone()))
    }

    fn refuse_one_too_many(&self, jobs: &mut BTreeMap<u64, Arc<Job>>) -> Result<(), String> {
        let running = jobs.values().filter(|job| job.running()).count();
        if running >= self.0.limits.running {
            return Err(format!(
                "{running} background jobs are running, the most allowed: stop one with job_kill first"
            ));
        }
        while jobs.len() >= self.0.limits.kept.max(1) {
            let Some(oldest) = jobs.iter().find(|(_, job)| !job.running()).map(|(key, _)| *key) else {
                break;
            };
            jobs.remove(&oldest);
        }
        Ok(())
    }

    /// Starts `command` in the background, under `label` (what the jobs list shows), and returns its id. Its
    /// timeout becomes the jobs' lifetime and its output goes to the job.
    ///
    /// # Errors
    ///
    /// The limit of running jobs is reached, or the executor could not start.
    pub async fn start(&self, command: ProcessCommand, label: &str) -> Result<String, String> {
        self.refuse_one_too_many(&mut lock(&self.0.jobs))?;
        let executor = (self.0.start)()
            .await
            .map_err(|error| format!("the job could not start: {}", error.message()))?;
        let number = self.0.next.fetch_add(1, Ordering::Relaxed);
        let (sender, channel) = InputChannel::new(16);
        let job = Arc::new(Job {
            id: format!("job{number}"),
            label: label.chars().take(120).collect(),
            started: Instant::now(),
            cancel: self.0.stop.child_token(),
            input: Mutex::new(Some(sender)),
            output: Mutex::new(Buffer {
                bytes: std::collections::VecDeque::new(),
                start: 0,
                read: 0,
                limit: self.0.limits.output_bytes,
            }),
            status: Mutex::new(Status {
                state: JobState::Running,
                ended: None,
            }),
            changed: Notify::new(),
        });
        {
            let mut jobs = lock(&self.0.jobs);
            self.refuse_one_too_many(&mut jobs)?;
            jobs.insert(number, Arc::clone(&job));
        }
        let writer = Arc::clone(&job);
        let command = command
            .timeout(self.0.limits.lifetime)
            .output_limit(0)
            .input_channel(channel)
            .on_output(OutputSink::new(move |_, bytes| writer.push(bytes)));
        let id = job.id.clone();
        tokio::spawn(async move {
            let cancel = job.cancel.clone();
            let state = match executor.execute(&command, &cancel).await {
                Ok(output) => {
                    for violation in &output.violations {
                        job.push(format!("\n[refused by the sandbox] {violation}\n").as_bytes());
                    }
                    match output.outcome {
                        Outcome::Exited { code } => JobState::Exited { code },
                        Outcome::TimedOut => JobState::OutlivedLifetime,
                    }
                }
                Err(error) if error.kind() == ErrorKind::Cancelled => JobState::Killed,
                Err(error) => JobState::Failed(error.message().to_owned()),
            };
            job.finish(state);
        });
        Ok(id)
    }

    fn job(&self, id: &str) -> Result<Arc<Job>, String> {
        let jobs = lock(&self.0.jobs);
        if let Some(job) = jobs.values().find(|job| job.id == id) {
            return Ok(Arc::clone(job));
        }
        if jobs.is_empty() {
            return Err(format!("no job `{id}`: no background job was started"));
        }
        let known: Vec<String> = jobs
            .values()
            .map(|job| format!("{} ({}, `{}`)", job.id, state_words(&job.state()), job.label))
            .collect();
        Err(format!("no job `{id}`; the jobs are: {}", known.join(", ")))
    }

    /// What `id` wrote since the last read (everything kept, with `from_start`), waiting up to `wait` for it to end
    /// or to wait for input.
    ///
    /// # Errors
    ///
    /// No such job.
    pub async fn read(
        &self,
        id: &str,
        from_start: bool,
        wait: Duration,
        cancel: &CancellationToken,
    ) -> Result<JobRead, String> {
        let job = self.job(id)?;
        Ok(job.read(from_start, wait, cancel).await)
    }

    /// Sends `input` to the standard input of `id`, then reads as [`Jobs::read`] does.
    ///
    /// # Errors
    ///
    /// No such job, a job that ended, or one that reads no input.
    pub async fn write(
        &self,
        id: &str,
        input: Vec<u8>,
        wait: Duration,
        cancel: &CancellationToken,
    ) -> Result<JobRead, String> {
        let job = self.job(id)?;
        let sender = lock(&job.input).clone();
        let Some(sender) = sender else {
            return Err(format!("job `{id}` has ended ({})", state_words(&job.state())));
        };
        match sender.try_send(input) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                return Err(format!("job `{id}` is not reading its input; try again later"));
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                return Err(format!(
                    "job `{id}` reads no input (a sandboxed command cannot be given any)"
                ));
            }
        }
        Ok(job.read(false, wait, cancel).await)
    }

    /// Stops `id` with its whole tree, and reads what it wrote last.
    ///
    /// # Errors
    ///
    /// No such job.
    pub async fn kill(&self, id: &str) -> Result<JobRead, String> {
        let job = self.job(id)?;
        job.cancel.cancel();
        job.ended(KILL_WAIT).await;
        Ok(job.read(false, Duration::ZERO, &CancellationToken::new()).await)
    }
}

fn state_words(state: &JobState) -> String {
    match state {
        JobState::Running => "running".to_owned(),
        JobState::Exited { code: Some(code) } => format!("exited with code {code}"),
        JobState::Exited { code: None } => "ended by a signal".to_owned(),
        JobState::Killed => "stopped".to_owned(),
        JobState::OutlivedLifetime => "stopped at the end of its lifetime".to_owned(),
        JobState::Failed(why) => format!("could not run: {why}"),
    }
}

/// A read as the model sees it.
fn render(read: &JobRead, limits: JobLimits) -> ToolOutput {
    let mut text = format!(
        "{}: {} ({} s)",
        read.id,
        state_words(&read.state),
        read.elapsed.as_secs()
    );
    if read.dropped > 0 {
        let _ = write!(
            text,
            "\n[... {} bytes went before they were read: a job keeps its last {} bytes]",
            read.dropped, limits.output_bytes
        );
    }
    let output = read.output.trim_end();
    if output.is_empty() {
        text.push_str("\n(no new output)");
    } else {
        text.push('\n');
        text.push_str(output);
    }
    let mut result = if matches!(read.state, JobState::Failed(_)) {
        ToolOutput::error(text)
    } else {
        ToolOutput::text(text)
    };
    result.structured = Some(json!({
        "job_id": read.id,
        "running": read.state == JobState::Running,
        "exit_code": match read.state { JobState::Exited { code } => code, _ => None },
        "dropped": read.dropped,
    }));
    result
}

fn wait(ms: Option<u64>, default: Duration, max: Duration) -> Duration {
    ms.map_or(default, Duration::from_millis).min(max)
}

/// Arguments of `job_output`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobOutputArgs {
    /// The id the shell tool gave when it started the job.
    pub job_id: String,
    /// Milliseconds to wait for the job to end or to wait for input. Default: 0 (answer at once); at most 60000.
    pub wait_ms: Option<u64>,
    /// Return all the output the job keeps, not only what is new since the last read.
    pub from_start: Option<bool>,
}

/// `job_output`: what a background job wrote since the last read, and where it is.
#[derive(Debug)]
pub struct JobOutput(Jobs);

impl TypedTool for JobOutput {
    type Args = JobOutputArgs;

    fn name(&self) -> &'static str {
        "job_output"
    }

    fn description(&self) -> &'static str {
        "Read what a background job wrote since the last read, and whether it still runs. With wait_ms, wait for it to \
         end or to wait for input (a prompt) before answering."
    }

    async fn run(&self, args: JobOutputArgs, ctx: &ToolContext) -> ToolOutput {
        let wait = wait(args.wait_ms, Duration::ZERO, MAX_OUTPUT_WAIT);
        match self
            .0
            .read(&args.job_id, args.from_start.unwrap_or(false), wait, &ctx.cancel)
            .await
        {
            Ok(read) => render(&read, self.0.limits()),
            Err(problem) => ToolOutput::error(problem),
        }
    }

    fn read_only(&self) -> bool {
        true
    }
}

/// The name of the monitor tool, for a host that defers it behind `tool_search`.
pub const MONITOR_TOOL: &str = "monitor";

/// The longest a `monitor` call watches, in seconds, and its default.
const MONITOR_MAX_SECONDS: u64 = 1800;
const MONITOR_DEFAULT_SECONDS: u64 = 120;
/// How long each look at the job lasts: the longest a match waits to be seen.
const MONITOR_SLICE: Duration = Duration::from_secs(1);
/// The most lines `monitor` returns: the last ones.
const MONITOR_LINES: usize = 80;

/// Arguments of `monitor`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MonitorArgs {
    /// The id the shell tool gave when it started the job.
    pub job_id: String,
    /// Text to wait for: the call returns at the first new line that holds it (any case). Without it, the call returns when
    /// the job ends.
    #[serde(default)]
    pub until: Option<String>,
    /// How long to watch, at most. Default 120; at most 1800.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

/// `monitor`: watch a background job until a line holds some text, or it ends, or the time is up. One call instead of many polls.
#[derive(Debug)]
pub struct Monitor(Jobs);

impl TypedTool for Monitor {
    type Args = MonitorArgs;

    fn name(&self) -> &'static str {
        MONITOR_TOOL
    }

    fn description(&self) -> &'static str {
        "Watch a background job (started with the shell tool in the background) until a new line holds the text in `until`, or the job          ends, or `timeout_seconds` pass. Returns the lines that matter instead of every poll: use it to wait for a server to be          ready, a build to finish or an error to show up."
    }

    async fn run(&self, args: MonitorArgs, ctx: &ToolContext) -> ToolOutput {
        let until = args
            .until
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_lowercase);
        let limit = Duration::from_secs(
            args.timeout_seconds
                .unwrap_or(MONITOR_DEFAULT_SECONDS)
                .clamp(1, MONITOR_MAX_SECONDS),
        );
        let started = Instant::now();
        let mut seen: Vec<String> = Vec::new();
        let mut partial = String::new();
        let mut matched = None;
        let last = loop {
            let read = match self.0.read(&args.job_id, false, MONITOR_SLICE, &ctx.cancel).await {
                Ok(read) => read,
                Err(problem) => return ToolOutput::error(problem),
            };
            partial.push_str(&read.output);
            // Whole lines only: the end of one that is still being written waits for the next look.
            while let Some(end) = partial.find('\n') {
                let line: String = partial.drain(..=end).collect();
                let line = line.trim_end().to_owned();
                if matched.is_none() && until.as_ref().is_some_and(|text| line.to_lowercase().contains(text)) {
                    matched = Some(seen.len());
                }
                seen.push(line);
            }
            let over = read.state != JobState::Running;
            if over && !partial.is_empty() {
                let line = std::mem::take(&mut partial);
                if matched.is_none() && until.as_ref().is_some_and(|text| line.to_lowercase().contains(text)) {
                    matched = Some(seen.len());
                }
                seen.push(line);
            }
            if matched.is_some() || over || started.elapsed() >= limit || ctx.cancel.is_cancelled() {
                break read;
            }
        };
        let why = match (&matched, &last.state) {
            (Some(_), _) => "a line matched".to_owned(),
            (None, JobState::Running) if ctx.cancel.is_cancelled() => "stopped".to_owned(),
            (None, JobState::Running) => format!(
                "{} s passed with no match; the job still runs",
                started.elapsed().as_secs()
            ),
            (None, state) => format!("the job ended: {}", state_words(state)),
        };
        // The lines: around the match when there is one, else the last ones.
        let (from, to) = match matched {
            Some(at) => (at.saturating_sub(5), (at + 6).min(seen.len())),
            None => (seen.len().saturating_sub(MONITOR_LINES), seen.len()),
        };
        let shown = &seen[from..to];
        let mut text = format!("{}: {why} ({} lines seen)", last.id, seen.len());
        if from > 0 {
            let _ = write!(
                text,
                "
[... {from} earlier lines left out]"
            );
        }
        if shown.is_empty() {
            text.push_str(
                "
(no output)",
            );
        } else {
            text.push('\n');
            text.push_str(&shown.join(
                "
",
            ));
        }
        let mut result = ToolOutput::text(text);
        result.structured = Some(json!({
            "job_id": last.id,
            "matched": matched.is_some(),
            "running": last.state == JobState::Running,
            "exit_code": match last.state { JobState::Exited { code } => code, _ => None },
        }));
        result
    }

    fn read_only(&self) -> bool {
        true
    }
}

/// Arguments of `write_stdin`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteStdinArgs {
    /// The id the shell tool gave when it started the job.
    pub job_id: String,
    /// The text to send to the job's standard input.
    pub input: String,
    /// Add a newline after the text, as pressing Enter does. Default: true.
    pub append_newline: Option<bool>,
    /// Milliseconds to wait for the answer: the read ends early at the next prompt or when the job ends. Default:
    /// 500; at most 30000.
    pub wait_ms: Option<u64>,
}

/// `write_stdin`: input for a background job (a REPL, a prompt), then what it answers.
#[derive(Debug)]
pub struct WriteStdin(Jobs);

impl TypedTool for WriteStdin {
    type Args = WriteStdinArgs;

    fn name(&self) -> &'static str {
        "write_stdin"
    }

    fn description(&self) -> &'static str {
        "Send text to a background job's standard input (a REPL, a question it asks) and read what it answers. The job \
         keeps its state between calls."
    }

    async fn run(&self, args: WriteStdinArgs, ctx: &ToolContext) -> ToolOutput {
        let mut input = args.input.into_bytes();
        if args.append_newline.unwrap_or(true) {
            input.push(b'\n');
        }
        let wait = wait(args.wait_ms, Duration::from_millis(500), MAX_INPUT_WAIT);
        match self.0.write(&args.job_id, input, wait, &ctx.cancel).await {
            Ok(read) => render(&read, self.0.limits()),
            Err(problem) => ToolOutput::error(problem),
        }
    }
}

/// Arguments of `job_kill`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobKillArgs {
    /// The id the shell tool gave when it started the job.
    pub job_id: String,
}

/// `job_kill`: stops a background job and everything it started.
#[derive(Debug)]
pub struct JobKill(Jobs);

impl TypedTool for JobKill {
    type Args = JobKillArgs;

    fn name(&self) -> &'static str {
        "job_kill"
    }

    fn description(&self) -> &'static str {
        "Stop a background job and everything it started, and read what it wrote last."
    }

    async fn run(&self, args: JobKillArgs, _ctx: &ToolContext) -> ToolOutput {
        match self.0.kill(&args.job_id).await {
            Ok(read) => render(&read, self.0.limits()),
            Err(problem) => ToolOutput::error(problem),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Buffer, looks_like_prompt};

    #[test]
    fn prompts_are_seen_at_the_end_only() {
        for prompt in [
            ">>> ",
            "In [3]: ",
            "user@host:~$ ",
            "root# ",
            "Continue? ",
            "Overwrite [y/N] ",
            "Password: ",
            "> ",
            "(gdb) ",
        ] {
            assert!(looks_like_prompt(&format!("banner\n{prompt}")), "{prompt}");
        }
        for not in [
            "",
            "\n  ",
            "tick 4\n",
            "a >>> b\nlistening on :3000\n",
            "Loading...",
            "key: value",
        ] {
            assert!(!looks_like_prompt(not), "{not:?}");
        }
    }

    fn buffer(limit: usize) -> Buffer {
        Buffer {
            bytes: std::collections::VecDeque::new(),
            start: 0,
            read: 0,
            limit,
        }
    }

    #[test]
    fn a_read_gives_what_is_new_and_says_what_went_unread() {
        let mut kept = buffer(8);
        kept.push(b"abcd");
        assert_eq!(kept.take(false, false), (b"abcd".to_vec(), 0));
        assert_eq!(kept.take(false, false), (Vec::new(), 0));
        kept.push(b"efghijkl");
        // 12 bytes written, the last 8 kept: all of them are new.
        assert_eq!(kept.take(false, false), (b"efghijkl".to_vec(), 0));
        kept.push(b"0123456789");
        assert_eq!(kept.take(false, false), (b"23456789".to_vec(), 2));
        assert_eq!(kept.take(true, false), (b"23456789".to_vec(), 0));
    }

    #[test]
    fn a_character_cut_in_two_waits_for_its_end() {
        let mut kept = buffer(64);
        let e_acute = "é".as_bytes();
        kept.push(&[b'a', e_acute[0]]);
        assert_eq!(kept.take(false, false), (b"a".to_vec(), 0));
        kept.push(&e_acute[1..]);
        assert_eq!(kept.take(false, false), (e_acute.to_vec(), 0));
        kept.push(&[e_acute[0]]);
        assert_eq!(kept.take(false, true), (vec![e_acute[0]], 0));
    }
}
