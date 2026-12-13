//! Background jobs, through the tools a model calls. The "shell" is this very binary: run as `<exe> -c <role>`, it
//! plays a dev server, a process tree, or a program that asks for input, so the tests need no real shell and run the
//! same on every system.
//!
//! It has no test harness (`harness = false` in `Cargo.toml`): `main` either plays a role or runs the tests.

// Test code: printing the results is its job, and failing loudly is what a test does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::io::{BufRead, Write};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_process::jobs::{ExecutorStart, JobLimits, Jobs};
use seshat_tools_process::process::{
    ExecFuture, Executor, InputChannel, Outcome, ProcessCommand, ProcessOutput, Stream,
};
use seshat_tools_process::shell::{Bash, Shell};

// ---- The roles ----

fn play(role: &str) -> ExitCode {
    let mut words = role.split_whitespace();
    let mut out = std::io::stdout();
    match words.next() {
        // A dev server: a banner, then a line every 50 ms, forever.
        Some("server") => {
            println!("listening on :3000");
            let mut tick = 0_u64;
            loop {
                println!("tick {tick}");
                out.flush().unwrap();
                tick += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        // A process that starts a child writing to a file, then waits; `ready>` reads like a prompt, so a read
        // returns as soon as it shows.
        Some("tree") => {
            let file = words.next().unwrap();
            // Left running on purpose: the test checks that stopping the job stops it too.
            #[allow(clippy::zombie_processes)]
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["-c", &format!("writer {file}")])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            print!("ready>");
            out.flush().unwrap();
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        Some("writer") => {
            let path = words.next().unwrap();
            loop {
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)
                    .unwrap();
                file.write_all(b".").unwrap();
                drop(file);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        // A build: a few lines with a pause between them, an error among them, then it ends by itself.
        Some("build") => {
            for line in ["compiling a", "compiling b", "error: boom", "compiling c", "finished"] {
                println!("{line}");
                out.flush().unwrap();
                std::thread::sleep(Duration::from_millis(150));
            }
            ExitCode::SUCCESS
        }
        // A program that asks, reads a line, answers, and asks again, until its input ends.
        Some("echo") => {
            let stdin = std::io::stdin();
            loop {
                print!("> ");
                out.flush().unwrap();
                let mut line = String::new();
                if stdin.lock().read_line(&mut line).unwrap() == 0 {
                    return ExitCode::SUCCESS;
                }
                println!("got {}", line.trim_end());
            }
        }
        _ => {
            eprintln!("unknown role `{role}`");
            ExitCode::FAILURE
        }
    }
}

// ---- Helpers ----

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// The shell tool playing roles, with `jobs`, and the job tools.
fn tools(jobs: &Jobs) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry
        .register_typed(Bash::new(Shell::posix(std::env::current_exe().unwrap())).with_jobs(jobs.clone()))
        .unwrap();
    jobs.register(&mut registry).unwrap();
    registry
}

async fn call(tools: &ToolRegistry, name: &str, input: Value) -> ToolOutput {
    let ctx = ToolContext::new(std::env::temp_dir(), CancellationToken::new());
    tools.call(name, input, &ctx).await
}

async fn start(tools: &ToolRegistry, role: &str) -> String {
    let started = call(tools, "bash", json!({"command": role, "run_in_background": true})).await;
    assert!(!started.is_error, "{}", started.text_content());
    started.structured.unwrap()["job_id"].as_str().unwrap().to_owned()
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("seshat-jobs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

/// Waits up to 5 s for `path` to grow, and says whether it did.
async fn grows(path: &Path) -> bool {
    let before = size(path);
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if size(path) > before {
            return true;
        }
    }
    false
}

// ---- The tests ----

async fn a_server_left_running_is_read_twice() {
    let jobs = Jobs::on_host(JobLimits::default());
    let tools = tools(&jobs);
    let id = start(&tools, "server").await;

    let first = call(&tools, "job_output", json!({"job_id": id, "wait_ms": 600})).await;
    let text = first.text_content();
    assert!(text.starts_with(&format!("{id}: running")), "{text}");
    assert!(text.contains("listening on :3000") && text.contains("tick 1"), "{text}");
    assert_eq!(first.structured.unwrap()["running"], true);

    let second = call(&tools, "job_output", json!({"job_id": id, "wait_ms": 300})).await;
    let text = second.text_content();
    assert!(!text.contains("listening"), "only what is new: {text}");
    assert!(text.contains("tick"), "{text}");

    let all = call(&tools, "job_output", json!({"job_id": id, "from_start": true})).await;
    assert!(all.text_content().contains("listening on :3000"));

    let killed = call(&tools, "job_kill", json!({"job_id": id})).await;
    assert!(
        killed.text_content().starts_with(&format!("{id}: stopped")),
        "{}",
        killed.text_content()
    );
    let missing = call(&tools, "job_output", json!({"job_id": "job99"})).await;
    assert!(missing.is_error);
    assert!(
        missing
            .text_content()
            .contains(&format!("the jobs are: {id} (stopped, `server`)"))
    );
}

async fn monitor_waits_for_a_line_for_the_end_or_for_the_time() {
    let jobs = Jobs::on_host(JobLimits::default());
    let tools = tools(&jobs);

    // A line that matches ends the wait at once, with the lines around it; the job goes on.
    let server = start(&tools, "server").await;
    let found = call(
        &tools,
        "monitor",
        json!({"job_id": server, "until": "TICK 3", "timeout_seconds": 20}),
    )
    .await;
    let text = found.text_content();
    assert!(text.contains("a line matched") && text.contains("tick 3"), "{text}");
    assert_eq!(found.structured.clone().unwrap()["matched"], true);
    assert_eq!(found.structured.unwrap()["running"], true);
    // Nothing that never shows: the time is up, the job still runs, and the last lines are given.
    let nothing = call(
        &tools,
        "monitor",
        json!({"job_id": server, "until": "never printed", "timeout_seconds": 2}),
    )
    .await;
    let text = nothing.text_content();
    assert!(
        text.contains("no match; the job still runs") && text.contains("tick"),
        "{text}"
    );
    call(&tools, "job_kill", json!({"job_id": server})).await;

    // Without `until` it waits for the end, and says how the job ended.
    let build = start(&tools, "build").await;
    let ended = call(&tools, "monitor", json!({"job_id": build, "timeout_seconds": 20})).await;
    let text = ended.text_content();
    assert!(
        text.contains("the job ended") && text.contains("error: boom") && text.contains("finished"),
        "{text}"
    );
    assert_eq!(ended.structured.unwrap()["running"], false);

    // An unknown job is an error that names the jobs.
    let missing = call(&tools, "monitor", json!({"job_id": "job99"})).await;
    assert!(missing.is_error);
}

async fn a_killed_job_takes_its_tree() {
    let jobs = Jobs::on_host(JobLimits::default());
    let tools = tools(&jobs);
    let file = scratch("tree");
    let id = start(&tools, &format!("tree {}", file.display())).await;
    let started = Instant::now();
    let ready = call(&tools, "job_output", json!({"job_id": id, "wait_ms": 10_000})).await;
    assert!(ready.text_content().contains("ready>"), "{}", ready.text_content());
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "a prompt ends the wait early"
    );
    assert!(grows(&file).await, "the grandchild writes");

    call(&tools, "job_kill", json!({"job_id": id})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let after = size(&file);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(size(&file), after, "the grandchild was stopped with the job");
    let _ = std::fs::remove_file(&file);
}

async fn input_reaches_a_waiting_command() {
    let jobs = Jobs::on_host(JobLimits::default());
    let tools = tools(&jobs);
    let id = start(&tools, "echo").await;
    let asked = call(&tools, "job_output", json!({"job_id": id, "wait_ms": 10_000})).await;
    assert!(asked.text_content().ends_with('>'), "{:?}", asked.text_content());

    let started = Instant::now();
    let answer = call(
        &tools,
        "write_stdin",
        json!({"job_id": id, "input": "hello", "wait_ms": 10_000}),
    )
    .await;
    assert!(!answer.is_error, "{}", answer.text_content());
    assert!(answer.text_content().contains("got hello"), "{}", answer.text_content());
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "the next prompt ends the wait"
    );
    let again = call(&tools, "write_stdin", json!({"job_id": id, "input": "é and more"})).await;
    assert!(
        again.text_content().contains("got é and more"),
        "{}",
        again.text_content()
    );
    call(&tools, "job_kill", json!({"job_id": id})).await;

    let ended = call(&tools, "write_stdin", json!({"job_id": id, "input": "late"})).await;
    assert!(
        ended.is_error && ended.text_content().contains("has ended"),
        "{}",
        ended.text_content()
    );
}

async fn the_limits_refuse_one_job_too_many() {
    let jobs = Jobs::on_host(JobLimits::default().running(1).lifetime(Duration::from_millis(400)));
    let tools = tools(&jobs);
    let first = start(&tools, "server").await;
    let refused = call(&tools, "bash", json!({"command": "server", "run_in_background": true})).await;
    assert!(refused.is_error, "{}", refused.text_content());
    assert!(
        refused
            .text_content()
            .contains("1 background jobs are running, the most allowed")
    );

    // Its lifetime stops the first one; the wait ends when it does.
    let started = Instant::now();
    let read = call(&tools, "job_output", json!({"job_id": first, "wait_ms": 10_000})).await;
    assert!(
        read.text_content().contains("stopped at the end of its lifetime"),
        "{}",
        read.text_content()
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let second = start(&tools, "server").await;
    assert_ne!(first, second);
    call(&tools, "job_kill", json!({"job_id": second})).await;

    let without = call(
        &{
            let mut registry = ToolRegistry::new();
            registry
                .register_typed(Bash::new(Shell::posix(std::env::current_exe().unwrap())))
                .unwrap();
            registry
        },
        "bash",
        json!({"command": "server", "run_in_background": true}),
    )
    .await;
    assert_eq!(without.text_content(), "background commands are not available here");
}

async fn the_jobs_stop_when_their_owner_goes() {
    let file = scratch("owner");
    {
        let jobs = Jobs::on_host(JobLimits::default());
        let tools = tools(&jobs);
        let id = start(&tools, &format!("tree {}", file.display())).await;
        call(&tools, "job_output", json!({"job_id": id, "wait_ms": 10_000})).await;
        assert!(grows(&file).await);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = size(&file);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(size(&file), after, "no job outlives its jobs");
    let _ = std::fs::remove_file(&file);
}

/// An executor that stands for a sandbox: it records the command, writes a line, takes no input, and runs until it
/// is cancelled.
struct FakeSandbox {
    runs: AtomicUsize,
}

impl Executor for FakeSandbox {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(async move {
            self.runs.fetch_add(1, Ordering::SeqCst);
            drop(command.input_stream().and_then(InputChannel::take));
            let script = command.arguments().last().unwrap().to_string_lossy().into_owned();
            if let Some(sink) = command.output_sink() {
                sink.send(Stream::Stdout, format!("sandboxed: {script}\n").as_bytes());
            }
            tokio::select! {
                () = cancel.cancelled() => Err(seshat_core_types::Error::cancelled()),
                () = tokio::time::sleep(command.time_limit()) => {
                    let mut output = ProcessOutput::new(Outcome::TimedOut, String::new(), String::new());
                    output.violations.push("write outside the folder".to_owned());
                    Ok(output)
                }
            }
        })
    }
}

async fn a_sandboxed_job_goes_through_its_executor() {
    let sandbox = Arc::new(FakeSandbox {
        runs: AtomicUsize::new(0),
    });
    let starts = Arc::new(AtomicUsize::new(0));
    let starter: ExecutorStart = {
        let (sandbox, starts) = (Arc::clone(&sandbox), Arc::clone(&starts));
        Arc::new(move || {
            starts.fetch_add(1, Ordering::SeqCst);
            let executor: Arc<dyn Executor> = sandbox.clone();
            Box::pin(async move { Ok(executor) })
        })
    };
    let jobs = Jobs::new(starter, JobLimits::default());
    let tools = tools(&jobs);
    let id = start(&tools, "server").await;
    let read = call(&tools, "job_output", json!({"job_id": id, "wait_ms": 200})).await;
    assert!(
        read.text_content().contains("sandboxed: server"),
        "{}",
        read.text_content()
    );
    let input = call(&tools, "write_stdin", json!({"job_id": id, "input": "x"})).await;
    assert!(
        input.is_error && input.text_content().contains("reads no input"),
        "{}",
        input.text_content()
    );
    call(&tools, "job_kill", json!({"job_id": id})).await;
    assert_eq!(
        (starts.load(Ordering::SeqCst), sandbox.runs.load(Ordering::SeqCst)),
        (1, 1)
    );

    // What the sandbox refused shows in the job's output.
    let short = Jobs::new(
        {
            let sandbox = Arc::clone(&sandbox);
            Arc::new(move || {
                let executor: Arc<dyn Executor> = sandbox.clone();
                Box::pin(async move { Ok(executor) })
            })
        },
        JobLimits::default().lifetime(Duration::from_millis(100)),
    );
    let tools = self::tools(&short);
    let id = start(&tools, "server").await;
    let read = call(&tools, "job_output", json!({"job_id": id, "wait_ms": 5_000})).await;
    assert!(
        read.text_content()
            .contains("[refused by the sandbox] write outside the folder"),
        "{}",
        read.text_content()
    );
}

type Test = fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("-c") {
        return play(args.get(2).map_or("", String::as_str));
    }
    let tests: &[(&str, Test)] = &[
        ("a_server_left_running_is_read_twice", || {
            Box::pin(a_server_left_running_is_read_twice())
        }),
        ("monitor_waits_for_a_line_for_the_end_or_for_the_time", || {
            Box::pin(monitor_waits_for_a_line_for_the_end_or_for_the_time())
        }),
        (
            "a_killed_job_takes_its_tree",
            || Box::pin(a_killed_job_takes_its_tree()),
        ),
        ("input_reaches_a_waiting_command", || {
            Box::pin(input_reaches_a_waiting_command())
        }),
        ("the_limits_refuse_one_job_too_many", || {
            Box::pin(the_limits_refuse_one_job_too_many())
        }),
        ("the_jobs_stop_when_their_owner_goes", || {
            Box::pin(the_jobs_stop_when_their_owner_goes())
        }),
        ("a_sandboxed_job_goes_through_its_executor", || {
            Box::pin(a_sandboxed_job_goes_through_its_executor())
        }),
    ];
    let filter = args.iter().skip(1).find(|arg| !arg.starts_with('-'));
    let (mut failed, mut ran) = (0, 0);
    for (name, test) in tests {
        if filter.is_some_and(|filter| !name.contains(filter.as_str())) {
            continue;
        }
        ran += 1;
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let runtime = runtime();
            runtime.block_on(test());
            runtime.shutdown_timeout(Duration::from_secs(2));
        }));
        println!("test {name} ... {}", if result.is_ok() { "ok" } else { "FAILED" });
        failed += usize::from(result.is_err());
    }
    println!(
        "\ntest result: {}. {} passed; {failed} failed",
        if failed == 0 { "ok" } else { "FAILED" },
        ran - failed
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
