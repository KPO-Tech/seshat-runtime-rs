//! The sandbox client against a fake sidecar (this very binary, run again with `--play-sidecar <scenario>`), and against the real `seshat-sandboxd` when `SESHAT_SANDBOXD` names its binary.
//!
//! It has no test harness (`harness = false` in `Cargo.toml`): the fake speaks binary frames on stdout, which the
//! harness's own lines would break. `main` either plays the sidecar or runs the tests.

// Test code: printing the results is its job, and failing loudly is what a test does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::future::Future;
use std::io::{Read, Write};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use seshat_agent_sandbox::{Level, Profile, Sandbox, SandboxConfig, Sandboxes};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolRegistry, Typed};
use seshat_core_types::ErrorKind;
use seshat_tools_process::jobs::{ExecutorStart, JobLimits, Jobs};
use seshat_tools_process::process::{Executor, InputChannel, Outcome, ProcessCommand};
use seshat_tools_process::shell::{Bash, Shell};

/// The argument that makes this binary play the sidecar, followed by the scenario.
const PLAY: &str = "--play-sidecar";
const REAL: &str = "SESHAT_SANDBOXD";

// ---- The fake sidecar ----

fn read_frame(input: &mut impl Read) -> Option<Value> {
    let mut length = [0_u8; 4];
    input.read_exact(&mut length).ok()?;
    let mut body = vec![0; u32::from_be_bytes(length) as usize];
    input.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap())
}

fn write_frame(out: &mut impl Write, frame: &Value) {
    let body = frame.to_string();
    out.write_all(&u32::try_from(body.len()).unwrap().to_be_bytes())
        .unwrap();
    out.write_all(body.as_bytes()).unwrap();
    out.flush().unwrap();
}

fn chunk(run_id: &Value, stream: &str, text: &str) -> Value {
    json!({"type": "chunk", "chunk": {"run_id": run_id, "stream": stream, "data": STANDARD.encode(text)}})
}

fn exit(run_id: &Value, code: i32, stdout_bytes: usize, violations: &[&str]) -> Value {
    json!({"type": "exit", "exit": {
        "run_id": run_id, "exit_code": code, "duration_ms": 1, "timed_out": false, "truncated": false,
        "stdout_bytes": stdout_bytes, "stderr_bytes": 4, "violations": violations
    }})
}

fn fake(scenario: &str) -> ExitCode {
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    let hello = read_frame(&mut input).unwrap();
    let minor = match scenario {
        "input" => 2,
        "places" => 3,
        "out" => 4,
        _ => 1,
    };
    let (major, level, reasons) = match scenario {
        "none" => (1, "none", vec!["no backend on this host"]),
        "degraded" => (1, "degraded", vec!["network is open"]),
        "major" => (2, "full", vec![]),
        _ => (1, "full", vec![]),
    };
    write_frame(
        &mut out,
        &json!({"type": "hello_ack", "hello_ack": {
            "protocol_major": major, "protocol_minor": minor, "server_version": "fake",
            "level": level, "capabilities": ["fs_confine", "job_object"], "degraded_reasons": reasons
        }}),
    );
    while let Some(frame) = read_frame(&mut input) {
        let run = &frame["run"];
        let id = &run["run_id"];
        if run["input"] == true {
            // Says back each piece of input as it comes; the end of the input ends it.
            let mut total = 0;
            while let Some(frame) = read_frame(&mut input) {
                if frame["type"] == "close_stdin" {
                    assert_eq!(frame["close_stdin"]["run_id"], *id);
                    break;
                }
                assert_eq!(frame["type"], "stdin");
                let bytes = STANDARD.decode(frame["stdin"]["data"].as_str().unwrap()).unwrap();
                total += bytes.len();
                write_frame(&mut out, &chunk(id, "stdout", &String::from_utf8(bytes).unwrap()));
            }
            write_frame(&mut out, &exit(id, 0, total, &[]));
            continue;
        }
        match run["command"].as_str().unwrap_or_default() {
            "wait" => {
                // Ends only once cancelled.
                let cancel = read_frame(&mut input).unwrap();
                assert_eq!(cancel, json!({"type": "cancel", "cancel": {"run_id": id}}));
                write_frame(&mut out, &exit(id, 1, 0, &[]));
            }
            "serve" => {
                // A server: a line, then nothing until it is cancelled.
                write_frame(&mut out, &chunk(id, "stdout", "serving on :8080\n"));
                let cancel = read_frame(&mut input).unwrap();
                assert_eq!(cancel, json!({"type": "cancel", "cancel": {"run_id": id}}));
                write_frame(&mut out, &exit(id, 1, 17, &[]));
            }
            "stall" => std::thread::sleep(Duration::from_hours(1)),
            "die" => return ExitCode::SUCCESS,
            _ => {
                // Says back what it was sent, so the test can check every field.
                let seen = json!({"hello": hello["hello"], "run": run}).to_string();
                write_frame(&mut out, &chunk(id, "stdout", &seen));
                write_frame(&mut out, &chunk(id, "stderr", "warn"));
                write_frame(
                    &mut out,
                    &exit(id, 3, seen.len() + 100, &["a write to D:/outside was refused"]),
                );
            }
        }
    }
    ExitCode::SUCCESS
}

// ---- The tests ----

/// With room for two, a command runs while another goes on; with room for one, it waits and can be cancelled. A session
/// that dies is not used again.
async fn commands_run_side_by_side_up_to_the_bound() {
    for bound in [2, 1] {
        let sandboxes = Arc::new(Sandboxes::new(fake_sandbox("full", |c| c).await.unwrap(), bound));
        // `wait` ends only once cancelled.
        let long = CancellationToken::new();
        let waiting = tokio::spawn({
            let (sandboxes, long) = (Arc::clone(&sandboxes), long.clone());
            async move { sandboxes.run(&shell_command("wait"), &long).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let short = CancellationToken::new();
        let command = shell_command("echo hi");
        let other = tokio::time::timeout(Duration::from_secs(5), async {
            let stop = short.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                stop.cancel();
            });
            sandboxes.run(&command, &short).await
        })
        .await
        .expect("it ran or was cancelled");
        if bound == 2 {
            assert_eq!(other.unwrap().outcome, Outcome::Exited { code: Some(3) });
        } else {
            assert_eq!(other.unwrap_err().kind(), ErrorKind::Cancelled);
        }
        long.cancel();
        assert_eq!(waiting.await.unwrap().unwrap_err().kind(), ErrorKind::Cancelled);
    }

    let sandboxes = Sandboxes::new(fake_sandbox("full", |c| c).await.unwrap(), 1);
    let cancel = CancellationToken::new();
    let died = sandboxes.run(&shell_command("die"), &cancel).await.unwrap_err();
    assert_eq!(died.kind(), ErrorKind::Unavailable);
    let after = sandboxes.run(&shell_command("echo again"), &cancel).await.unwrap();
    assert_eq!(after.outcome, Outcome::Exited { code: Some(3) });
}

/// Starts the fake playing `scenario`, with `change` applied to its configuration.
async fn fake_sandbox(
    scenario: &str,
    change: impl FnOnce(SandboxConfig) -> SandboxConfig,
) -> seshat_core_types::Result<Sandbox> {
    let config = SandboxConfig::new(std::env::current_exe().unwrap())
        .arg(PLAY)
        .arg(scenario);
    Sandbox::start(change(config)).await
}

fn shell_command(script: &str) -> ProcessCommand {
    ProcessCommand::new("sh", ".").arg("-c").arg(script)
}

async fn handshake_reports_what_the_sidecar_enforces() {
    let sandbox = fake_sandbox("full", |c| c).await.unwrap();
    assert_eq!(sandbox.level(), Level::Full);
    assert_eq!(sandbox.capabilities(), ["fs_confine", "job_object"]);
    assert_eq!(sandbox.server_version(), "fake");

    let degraded = fake_sandbox("degraded", |c| c).await.unwrap();
    assert_eq!(
        (degraded.level(), degraded.degraded_reasons()),
        (Level::Degraded, ["network is open".to_owned()].as_slice())
    );
}

async fn no_sandbox_is_never_a_silent_host_run() {
    let none = fake_sandbox("none", |c| c).await.unwrap_err();
    assert_eq!(none.kind(), ErrorKind::Unavailable);
    assert!(none.message().contains("no backend on this host"), "{}", none.message());
    let below = fake_sandbox("degraded", |c| c.require(Level::Full)).await.unwrap_err();
    assert!(
        below.message().contains("below what is required (Full)"),
        "{}",
        below.message()
    );
    let major = fake_sandbox("major", |c| c).await.unwrap_err();
    assert!(major.message().contains("protocol 2"), "{}", major.message());
    let missing = Sandbox::start(SandboxConfig::new("seshat-no-such-sidecar"))
        .await
        .unwrap_err();
    assert!(missing.message().contains("could not start"), "{}", missing.message());
}

async fn a_run_sends_every_field_and_reads_the_output() {
    let profile = Profile::Project {
        capability_sid: "S-1-5-21-1".into(),
        deny_read: vec![PathBuf::from("C:/secrets")],
    };
    let sandbox = fake_sandbox("full", |c| c.profile(profile).allow_network(true))
        .await
        .unwrap();
    let command = shell_command("echo hi")
        .inherit_env(Vec::<String>::new())
        .env("ONLY", "this")
        .timeout(Duration::from_secs(7))
        .output_limit(1000);
    let output = sandbox.run(&command, &CancellationToken::new()).await.unwrap();
    assert_eq!(output.outcome, Outcome::Exited { code: Some(3) });
    let (seen, marker) = output.stdout.split_once("\n[...").unwrap();
    assert_eq!(marker, " 100 bytes omitted ...]\n");
    assert_eq!(output.stdout_omitted, 100);
    assert_eq!(output.stderr, "warn");
    assert_eq!(output.violations, ["a write to D:/outside was refused"]);

    let seen: Value = serde_json::from_str(seen).unwrap();
    let hello = &seen["hello"];
    assert_eq!(
        (hello["profile"].as_str(), hello["capability_sid"].as_str()),
        (Some("project"), Some("S-1-5-21-1"))
    );
    assert_eq!(hello["deny_read"], json!(["C:/secrets"]));
    assert_eq!(
        (hello["protocol_major"].as_u64(), hello["protocol_minor"].as_u64()),
        (Some(1), Some(4)),
        "1.4: a command let out of the confinement of writes"
    );
    let run = &seen["run"];
    // Sorted: with `serde_json`'s `preserve_order` (turned on by a dependency of the window), keys keep their order.
    let mut fields: Vec<&str> = run.as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "allow_network",
            "command",
            "env",
            "max_output_bytes",
            "run_id",
            "shell",
            "timeout_ms",
            "work_dir"
        ],
        "exactly the fields of protocol 1.1"
    );
    assert_eq!(run["command"], "echo hi");
    assert_eq!(run["shell"], json!(["sh", "-c"]));
    assert_eq!(
        run["env"],
        json!({"ONLY": "this"}),
        "nothing inherited but what the command names"
    );
    assert_eq!(
        (run["timeout_ms"].as_u64(), run["max_output_bytes"].as_u64()),
        (Some(7000), Some(1000))
    );
    assert_eq!(run["allow_network"], true);
    assert!(PathBuf::from(run["work_dir"].as_str().unwrap()).is_absolute());
}

async fn the_shell_tool_runs_through_the_sandbox() {
    let sandbox = fake_sandbox("full", |c| c).await.unwrap();
    let shell = Shell::detect();
    let bash = Typed::new(Bash::new(shell).with_executor(Arc::new(sandbox)));
    let output = bash
        .call(
            json!({"command": "echo hi"}),
            &ToolContext::new(".", CancellationToken::new()),
        )
        .await;
    assert!(output.is_error, "exit code 3");
    let text = output.text_content();
    assert!(text.starts_with("exit code 3"), "{text}");
    assert!(
        text.contains("[refused by the sandbox] a write to D:/outside was refused"),
        "{text}"
    );
}

async fn a_cancel_is_sent_and_the_sandbox_goes_on() {
    let sandbox = fake_sandbox("full", |c| c).await.unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stopper.cancel();
    });
    let error = sandbox.run(&shell_command("wait"), &cancel).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    let next = sandbox
        .run(&shell_command("again"), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(next.outcome, Outcome::Exited { code: Some(3) });
}

async fn a_sidecar_that_stalls_or_dies_is_given_up() {
    let sandbox = fake_sandbox("full", |c| c.grace(Duration::from_millis(300)))
        .await
        .unwrap();
    let started = Instant::now();
    let stalled = sandbox
        .run(
            &shell_command("stall").timeout(Duration::from_millis(100)),
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        stalled.message().contains("did not say the command ended"),
        "{}",
        stalled.message()
    );
    let refused = sandbox
        .run(&shell_command("again"), &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(
        refused.message(),
        "the sandbox stopped; start a new one",
        "refused at once, nothing sent"
    );

    let sandbox = fake_sandbox("full", |c| c).await.unwrap();
    let died = sandbox
        .run(&shell_command("die"), &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(died.message().contains("the sandbox stopped"), "{}", died.message());
}

async fn what_the_protocol_cannot_carry_is_refused() {
    let sandbox = fake_sandbox("full", |c| c).await.unwrap();
    let cancel = CancellationToken::new();
    let input = sandbox
        .run(&shell_command("cat").stdin("data"), &cancel)
        .await
        .unwrap_err();
    assert_eq!(input.kind(), ErrorKind::InvalidInput);
    let bare = sandbox.run(&ProcessCommand::new("ls", "."), &cancel).await.unwrap_err();
    assert!(bare.message().contains("its script as its last argument"));
}

/// A background job gets a sidecar of its own: its output comes as the sidecar sends it, it takes no input, and
/// `job_kill` cancels it there while the other jobs go on.
async fn a_background_job_runs_in_a_sandbox_of_its_own() {
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let start: ExecutorStart = {
        let started = Arc::clone(&started);
        Arc::new(move || {
            started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async {
                let sandbox: Arc<dyn Executor> = Arc::new(fake_sandbox("full", |c| c).await?);
                Ok(sandbox)
            })
        })
    };
    let jobs = Jobs::new(start, JobLimits::default());
    let mut tools = ToolRegistry::new();
    tools
        .register_typed(Bash::new(Shell::detect()).with_jobs(jobs.clone()))
        .unwrap();
    jobs.register(&mut tools).unwrap();
    let ctx = ToolContext::new(".", CancellationToken::new());
    let mut ids = Vec::new();
    for _ in 0..2 {
        let started = tools
            .call("bash", json!({"command": "serve", "run_in_background": true}), &ctx)
            .await;
        assert!(!started.is_error, "{}", started.text_content());
        ids.push(started.structured.unwrap()["job_id"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        started.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "one sidecar per job"
    );
    for id in &ids {
        let read = tools
            .call("job_output", json!({"job_id": id, "wait_ms": 2000}), &ctx)
            .await;
        assert!(
            read.text_content().contains("serving on :8080"),
            "{}",
            read.text_content()
        );
    }
    let input = tools
        .call("write_stdin", json!({"job_id": ids[0], "input": "q"}), &ctx)
        .await;
    assert!(
        input.text_content().contains("reads no input"),
        "{}",
        input.text_content()
    );
    let killed = tools.call("job_kill", json!({"job_id": ids[0]}), &ctx).await;
    assert!(killed.text_content().contains(": stopped"), "{}", killed.text_content());
    let other = tools.call("job_output", json!({"job_id": ids[1]}), &ctx).await;
    assert!(other.text_content().contains(": running"), "{}", other.text_content());
    tools.call("job_kill", json!({"job_id": ids[1]}), &ctx).await;
}

/// The folders a command may also write reach a sidecar of 1.3, named from their root; an older one is not sent the
/// command at all, which would run without them.
async fn the_folders_a_command_may_write_reach_a_sidecar_that_takes_them() {
    let cancel = CancellationToken::new();
    let command = shell_command("echo hi").writable([PathBuf::from("beside")]);
    let sandbox = fake_sandbox("places", |c| c).await.unwrap();
    let ran = sandbox.run(&command, &cancel).await.unwrap();
    let seen: Value = serde_json::from_str(ran.stdout.split("\n[...").next().unwrap()).unwrap();
    let writable = seen["run"]["writable"].as_array().unwrap();
    assert_eq!(writable.len(), 1, "{seen}");
    let folder = PathBuf::from(writable[0].as_str().unwrap());
    assert!(folder.is_absolute() && folder.ends_with("beside"), "{seen}");

    let older = fake_sandbox("input", |c| c).await.unwrap();
    let refused = older.run(&command, &cancel).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert!(refused.message().contains("protocol 1.2"), "{}", refused.message());
}

/// A command let out reaches a sidecar of 1.4, and no older one, which would confine it.
async fn a_command_let_out_reaches_a_sidecar_that_lets_it() {
    let cancel = CancellationToken::new();
    let command = shell_command("echo hi").unconfined();
    let sandbox = fake_sandbox("out", |c| c).await.unwrap();
    let ran = sandbox.run(&command, &cancel).await.unwrap();
    let seen: Value = serde_json::from_str(ran.stdout.split("\n[...").next().unwrap()).unwrap();
    assert_eq!(seen["run"]["unconfined"], true, "{seen}");
    let confined = sandbox.run(&shell_command("echo hi"), &cancel).await.unwrap();
    assert!(!confined.stdout.contains("unconfined"), "{confined:?}");

    let older = fake_sandbox("places", |c| c).await.unwrap();
    let refused = older.run(&command, &cancel).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert!(refused.message().contains("protocol 1.3"), "{}", refused.message());
}

/// Input reaches a sidecar of 1.2: bytes given up front, then a channel fed while it runs; an older sidecar runs a
/// command with a channel without it, and refuses bytes it cannot pass.
async fn input_reaches_a_sidecar_that_takes_it() {
    let cancel = CancellationToken::new();
    let sandbox = fake_sandbox("input", |c| c).await.unwrap();
    let given = sandbox
        .run(&shell_command("cat").stdin("given"), &cancel)
        .await
        .unwrap();
    assert_eq!(given.stdout, "given");

    let (sender, channel) = InputChannel::new(4);
    let feeding = tokio::spawn(async move {
        for piece in ["one ", "two"] {
            sender.send(piece.as_bytes().to_vec()).await.unwrap();
        }
    });
    let fed = sandbox
        .run(&shell_command("cat").input_channel(channel), &cancel)
        .await
        .unwrap();
    feeding.await.unwrap();
    assert_eq!(fed.stdout, "one two", "in order, then the end of the input ended it");

    // A sidecar of 1.1: the command runs without its channel, whose sender learns that nothing reads.
    let older = fake_sandbox("full", |c| c).await.unwrap();
    let (sender, channel) = InputChannel::new(4);
    let ran = older
        .run(&shell_command("echo").input_channel(channel), &cancel)
        .await
        .unwrap();
    let seen: Value =
        serde_json::from_str(ran.stdout.lines().next().unwrap_or_default()).unwrap_or_else(|_| panic!("{ran:?}"));
    assert!(
        seen["run"].get("input").is_none(),
        "no field a 1.1 sidecar refuses: {seen}"
    );
    assert!(sender.send(b"x".to_vec()).await.is_err());
    let refused = older
        .run(&shell_command("cat").stdin("data"), &cancel)
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert!(refused.message().contains("protocol 1.1"), "{}", refused.message());
}

/// The real sidecar, `strict` profile: a command runs in its folder, a write elsewhere is refused.
async fn the_real_sidecar_confines_a_command() {
    let Some(program) = std::env::var_os(REAL) else {
        println!("  (skipped: set {REAL} to the seshat-sandboxd binary)");
        return;
    };
    let sandbox = Sandbox::start(SandboxConfig::new(program)).await.unwrap();
    println!(
        "  level {:?}, capabilities {:?}, missing {:?}",
        sandbox.level(),
        sandbox.capabilities(),
        sandbox.degraded_reasons()
    );
    // The folder to escape to: not under `/tmp`, which a Linux command may write.
    let outside = if cfg!(windows) {
        tempfile::tempdir()
    } else {
        tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))
    }
    .unwrap();
    let work = tempfile::tempdir().unwrap();
    let (shell, flag) = if cfg!(windows) {
        ("C:\\Windows\\System32\\cmd.exe", "/c")
    } else {
        ("/bin/sh", "-c")
    };
    let run = |script: String| ProcessCommand::new(shell, work.path()).arg(flag).arg(script);
    let cancel = CancellationToken::new();
    let hello = sandbox
        .run(
            &run(
                "echo hello> inside.txt && type inside.txt".replace("type", if cfg!(windows) { "type" } else { "cat" })
            ),
            &cancel,
        )
        .await
        .unwrap();
    assert!(hello.success(), "{hello:?}");
    assert_eq!(hello.stdout.trim(), "hello");
    let target = outside.path().join("escaped.txt");
    let escape = sandbox
        .run(&run(format!("echo x> \"{}\"", target.display())), &cancel)
        .await
        .unwrap();
    println!(
        "  write outside: {:?}, stderr {:?}",
        escape.outcome,
        escape.stderr.trim()
    );
    assert!(!target.exists(), "the write outside the folder was refused");

    // A background job in a sidecar of its own: its output comes while it runs, and job_kill stops it.
    let start: ExecutorStart = Arc::new(move || {
        let program = std::env::var_os(REAL).unwrap_or_default();
        Box::pin(async move {
            let sandbox: Arc<dyn Executor> = Arc::new(Sandbox::start(SandboxConfig::new(program)).await?);
            Ok(sandbox)
        })
    });
    let jobs = Jobs::new(start, JobLimits::default());
    let script = if cfg!(windows) {
        "echo started& powershell -NoProfile -Command Start-Sleep 30"
    } else {
        "echo started; sleep 30"
    };
    let id = jobs.start(run(script.to_owned()), "wait").await.unwrap();
    let read = jobs.read(&id, false, Duration::from_secs(10), &cancel).await.unwrap();
    println!("  job: {:?} {:?}", read.state, read.output.trim());
    let started = Instant::now();
    let killed = jobs.kill(&id).await.unwrap();
    println!("  killed: {:?} after {:?}", killed.state, started.elapsed());
    assert_eq!(killed.state, seshat_tools_process::jobs::JobState::Killed);
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// The real sidecar (1.2): a command waits for its input while another session of the same sandbox runs a command
/// beside it; then the line it is fed comes back and the end of its input ends it.
async fn the_real_sidecar_feeds_a_live_command() {
    let Some(program) = std::env::var_os(REAL) else {
        println!("  (skipped: set {REAL} to the seshat-sandboxd binary)");
        return;
    };
    if !cfg!(windows) {
        println!("  (skipped: the command is cmd's)");
        return;
    }
    let sandbox = Arc::new(Sandbox::start(SandboxConfig::new(program)).await.unwrap());
    let work = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let (sender, channel) = InputChannel::new(4);
    // `set /p` is cmd's own: it reads one line of stdin.
    let live = ProcessCommand::new("C:\\Windows\\System32\\cmd.exe", work.path())
        .args(["/v:on", "/d", "/c", "set /p line=& echo got !line!"])
        .input_channel(channel)
        .timeout(Duration::from_mins(1));
    let running = {
        let sandbox = Arc::clone(&sandbox);
        let cancel = cancel.clone();
        tokio::spawn(async move { sandbox.run(&live, &cancel).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let beside = sandbox.session().await.unwrap();
    let other = beside
        .run(
            &ProcessCommand::new("C:\\Windows\\System32\\cmd.exe", work.path()).args(["/d", "/c", "echo beside"]),
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(
        other.stdout.trim(),
        "beside",
        "another session runs beside the live one"
    );
    assert!(!running.is_finished(), "the live command still waits for its input");
    sender.send(b"line one\r\n".to_vec()).await.unwrap();
    drop(sender);
    let done = tokio::time::timeout(Duration::from_secs(20), running)
        .await
        .expect("it ends once fed")
        .unwrap()
        .unwrap();
    assert!(done.success(), "{done:?}");
    assert!(done.stdout.contains("got line one"), "{done:?}");
}

/// The real sidecar's own refusals, spoken to frame by frame: input outside a run, input for a run that takes none
/// or for another run, and a second run while one is in flight; none of them stops the run in flight.
fn the_real_sidecar_refuses_input_it_cannot_take() {
    let Some(program) = std::env::var_os(REAL) else {
        println!("  (skipped: set {REAL} to the seshat-sandboxd binary)");
        return;
    };
    if !cfg!(windows) {
        println!("  (skipped: the command is cmd's)");
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new(program)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    write_frame(
        &mut to,
        &json!({"type": "hello", "hello": {"protocol_major": 1, "protocol_minor": 2, "client_version": "test"}}),
    );
    let ack = read_frame(&mut from).unwrap();
    assert_eq!(ack["hello_ack"]["protocol_minor"], 4, "{ack}");
    let stdin =
        |run_id: &str, text: &str| json!({"type": "stdin", "stdin": {"run_id": run_id, "data": STANDARD.encode(text)}});

    write_frame(&mut to, &stdin("r1", "early\r\n"));
    assert_eq!(read_frame(&mut from).unwrap()["error"]["code"], "idle_stdin");

    let mut env = serde_json::Map::new();
    for key in ["SystemRoot", "SystemDrive", "PATH", "ComSpec"] {
        if let Ok(value) = std::env::var(key) {
            env.insert(key.to_owned(), Value::String(value));
        }
    }
    let run = |run_id: &str, input: bool| {
        json!({"type": "run", "run": {
            "run_id": run_id, "command": "set /p line=& echo got !line!",
            "shell": ["C:\\Windows\\System32\\cmd.exe", "/v:on", "/d", "/c"],
            "work_dir": work.path().to_string_lossy(), "env": env, "allow_network": false,
            "timeout_ms": 30_000, "max_output_bytes": 0, "input": input
        }})
    };
    write_frame(&mut to, &run("r1", true));
    write_frame(&mut to, &run("r2", false));
    write_frame(&mut to, &stdin("r9", "elsewhere\r\n"));
    write_frame(&mut to, &stdin("r1", "line one\r\n"));
    write_frame(
        &mut to,
        &json!({"type": "close_stdin", "close_stdin": {"run_id": "r1"}}),
    );
    let (mut errors, mut out) = (Vec::new(), String::new());
    loop {
        let frame = read_frame(&mut from).expect("a frame");
        match frame["type"].as_str() {
            Some("error") => errors.push(frame["error"]["code"].as_str().unwrap().to_owned()),
            Some("chunk") => out.push_str(
                &String::from_utf8(STANDARD.decode(frame["chunk"]["data"].as_str().unwrap()).unwrap()).unwrap(),
            ),
            Some("exit") => {
                assert_eq!(frame["exit"]["run_id"], "r1");
                assert_eq!(frame["exit"]["exit_code"], 0, "{frame}");
                break;
            }
            _ => {}
        }
    }
    assert_eq!(errors, ["busy", "no_input"]);
    assert!(out.contains("got line one"), "the run went on: {out}");

    // A run without input: its stdin is the null device, and input for it is refused.
    write_frame(&mut to, &run("r3", false));
    write_frame(&mut to, &stdin("r3", "ignored\r\n"));
    let mut errors = Vec::new();
    loop {
        let frame = read_frame(&mut from).expect("a frame");
        match frame["type"].as_str() {
            Some("error") => errors.push(frame["error"]["code"].as_str().unwrap().to_owned()),
            Some("exit") => break,
            _ => {}
        }
    }
    // The run may end before the frame is read: then the input is outside a run.
    assert!(errors == ["no_input"] || errors.is_empty(), "{errors:?}");
    if errors.is_empty() {
        assert_eq!(read_frame(&mut from).unwrap()["error"]["code"], "idle_stdin");
    }
    drop(to);
    let _ = child.wait();
}

/// The client gone during a live run (an app that exits without ending its session): the sidecar cancels the run,
/// its tree with it, and exits (14.10g9). Before, a command waiting on its input lived on with the sidecar.
fn the_real_sidecar_ends_a_run_when_its_client_goes() {
    let Some(program) = std::env::var_os(REAL) else {
        println!("  (skipped: set {REAL} to the seshat-sandboxd binary)");
        return;
    };
    if !cfg!(windows) {
        println!("  (skipped: the command is cmd's)");
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new(program)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    write_frame(
        &mut to,
        &json!({"type": "hello", "hello": {"protocol_major": 1, "protocol_minor": 2, "client_version": "test"}}),
    );
    assert!(read_frame(&mut from).unwrap()["hello_ack"].is_object());
    let mut env = serde_json::Map::new();
    for key in ["SystemRoot", "SystemDrive", "PATH", "ComSpec"] {
        if let Ok(value) = std::env::var(key) {
            env.insert(key.to_owned(), Value::String(value));
        }
    }
    // Waits for a line, then leaves a mark: the mark means the run went on after its client (its input closed rather
    // than the run killed). No `ping` to wait: without the network it fails at once.
    write_frame(
        &mut to,
        &json!({"type": "run", "run": {
            "run_id": "r1", "command": "set /p line=& echo late>late.txt",
            "shell": [r"C:\Windows\System32\cmd.exe", "/d", "/c"],
            "work_dir": work.path().to_string_lossy(), "env": env, "allow_network": false,
            "timeout_ms": 60_000, "max_output_bytes": 0, "input": true
        }}),
    );
    std::thread::sleep(std::time::Duration::from_millis(500));
    drop(to);
    let started = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "the sidecar outlived its client"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    println!("  the sidecar ended {:?} after its client", started.elapsed());
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(
        !work.path().join("late.txt").exists(),
        "the run went on after its client"
    );
}

type Test = fn() -> Pin<Box<dyn Future<Output = ()>>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(PLAY) {
        return fake(args.get(2).map_or("full", String::as_str));
    }
    let tests: &[(&str, Test)] = &[
        ("commands_run_side_by_side_up_to_the_bound", || {
            Box::pin(commands_run_side_by_side_up_to_the_bound())
        }),
        ("handshake_reports_what_the_sidecar_enforces", || {
            Box::pin(handshake_reports_what_the_sidecar_enforces())
        }),
        ("no_sandbox_is_never_a_silent_host_run", || {
            Box::pin(no_sandbox_is_never_a_silent_host_run())
        }),
        ("a_run_sends_every_field_and_reads_the_output", || {
            Box::pin(a_run_sends_every_field_and_reads_the_output())
        }),
        ("the_shell_tool_runs_through_the_sandbox", || {
            Box::pin(the_shell_tool_runs_through_the_sandbox())
        }),
        ("a_cancel_is_sent_and_the_sandbox_goes_on", || {
            Box::pin(a_cancel_is_sent_and_the_sandbox_goes_on())
        }),
        ("a_sidecar_that_stalls_or_dies_is_given_up", || {
            Box::pin(a_sidecar_that_stalls_or_dies_is_given_up())
        }),
        ("what_the_protocol_cannot_carry_is_refused", || {
            Box::pin(what_the_protocol_cannot_carry_is_refused())
        }),
        ("a_background_job_runs_in_a_sandbox_of_its_own", || {
            Box::pin(a_background_job_runs_in_a_sandbox_of_its_own())
        }),
        (
            "the_folders_a_command_may_write_reach_a_sidecar_that_takes_them",
            || Box::pin(the_folders_a_command_may_write_reach_a_sidecar_that_takes_them()),
        ),
        ("a_command_let_out_reaches_a_sidecar_that_lets_it", || {
            Box::pin(a_command_let_out_reaches_a_sidecar_that_lets_it())
        }),
        ("input_reaches_a_sidecar_that_takes_it", || {
            Box::pin(input_reaches_a_sidecar_that_takes_it())
        }),
        ("the_real_sidecar_confines_a_command", || {
            Box::pin(the_real_sidecar_confines_a_command())
        }),
        ("the_real_sidecar_feeds_a_live_command", || {
            Box::pin(the_real_sidecar_feeds_a_live_command())
        }),
        ("the_real_sidecar_ends_a_run_when_its_client_goes", || {
            Box::pin(async { the_real_sidecar_ends_a_run_when_its_client_goes() })
        }),
        ("the_real_sidecar_refuses_input_it_cannot_take", || {
            Box::pin(async { the_real_sidecar_refuses_input_it_cannot_take() })
        }),
    ];
    let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
    let mut failed = 0;
    let mut ran = 0;
    for (name, test) in tests {
        if filter.as_deref().is_some_and(|filter| !name.contains(filter)) {
            continue;
        }
        ran += 1;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| runtime.block_on(test())));
        if result.is_ok() {
            println!("test {name} ... ok");
        } else {
            failed += 1;
            println!("test {name} ... FAILED");
        }
    }
    println!(
        "\ntest result: {}. {} passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out",
        if failed == 0 { "ok" } else { "FAILED" },
        ran - failed
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
