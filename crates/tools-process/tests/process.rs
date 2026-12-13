//! The process helper, run against this very binary: started with `SESHAT_PROCESS_HELPER` set, it plays the child
//! process (print, echo its input, sleep, start a grandchild...), so every case is the same Rust code on Windows, Linux
//! and macOS, with no shell or system tool.
//!
//! It has no test harness (`harness = false` in `Cargo.toml`): `main` either plays a child or runs the tests.

// Test code: printing the results is its job, and failing loudly is what a test does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use seshat_agent_tools::CancellationToken;
use seshat_core_types::ErrorKind;
use seshat_tools_process::process::{Outcome, ProcessCommand, run};

const MODE: &str = "SESHAT_PROCESS_HELPER";
const FILE: &str = "SESHAT_PROCESS_HELPER_FILE";
const BYTES: &str = "SESHAT_PROCESS_HELPER_BYTES";
const EXIT: &str = "SESHAT_PROCESS_HELPER_EXIT";

fn main() -> ExitCode {
    if let Ok(mode) = std::env::var(MODE) {
        return helper(&mode);
    }
    let tests: &[(&str, fn())] = &[
        (
            "a_non_zero_exit_is_an_outcome_with_both_streams",
            a_non_zero_exit_is_an_outcome_with_both_streams,
        ),
        (
            "long_output_is_truncated_and_says_so",
            long_output_is_truncated_and_says_so,
        ),
        ("stdin_is_written_then_closed", stdin_is_written_then_closed),
        (
            "only_allow_listed_variables_are_inherited",
            only_allow_listed_variables_are_inherited,
        ),
        ("a_timeout_kills_the_command", a_timeout_kills_the_command),
        ("cancel_kills_a_child_of_a_child", cancel_kills_a_child_of_a_child),
        ("dropping_the_call_kills_the_tree", dropping_the_call_kills_the_tree),
        (
            "what_a_command_leaves_running_is_killed_when_it_exits",
            what_a_command_leaves_running_is_killed_when_it_exits,
        ),
        ("a_missing_program_is_a_tool_error", a_missing_program_is_a_tool_error),
    ];
    let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
    let mut failed = 0;
    for (name, test) in tests {
        if filter.as_deref().is_some_and(|filter| !name.contains(filter)) {
            continue;
        }
        let result = std::panic::catch_unwind(AssertUnwindSafe(test));
        println!("test {name} ... {}", if result.is_ok() { "ok" } else { "FAILED" });
        failed += usize::from(result.is_err());
    }
    println!(
        "\ntest result: {}. {failed} failed",
        if failed == 0 { "ok" } else { "FAILED" }
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// ---- The child side ----

fn helper(mode: &str) -> ExitCode {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    match mode {
        "print" => {
            let bytes: usize = var(BYTES).parse().unwrap_or(0);
            let digits: Vec<u8> = b"0123456789".iter().copied().cycle().take(bytes).collect();
            std::io::stdout().write_all(&digits).unwrap();
            eprint!("warning");
            return ExitCode::from(var(EXIT).parse::<u8>().unwrap_or(0));
        }
        "echo" => {
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input).unwrap();
            std::io::stdout().write_all(&input).unwrap();
        }
        "env" => {
            for (name, _) in std::env::vars() {
                println!("{name}");
            }
        }
        "sleep" => std::thread::sleep(Duration::from_mins(1)),
        "heartbeat" => loop {
            let mut file = OpenOptions::new().create(true).append(true).open(var(FILE)).unwrap();
            file.write_all(b".").unwrap();
            drop(file);
            std::thread::sleep(Duration::from_millis(50));
        },
        "grandchild" | "grandchild-then-exit" => {
            // Left running on purpose: the process helper must kill it.
            #[allow(clippy::zombie_processes)]
            std::process::Command::new(std::env::current_exe().unwrap())
                .env(MODE, "heartbeat")
                .env(FILE, var(FILE))
                .spawn()
                .unwrap();
            if mode == "grandchild" {
                std::thread::sleep(Duration::from_mins(1));
            }
        }
        _ => return ExitCode::FAILURE,
    }
    ExitCode::SUCCESS
}

// ---- The tests ----

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let output = runtime.block_on(future);
    // On Windows tokio reads child pipes on blocking threads; if a process the helper failed to kill still holds a
    // pipe, a normal shutdown would wait for it forever and the test would hang instead of failing.
    runtime.shutdown_background();
    output
}

fn helper_command(mode: &str) -> ProcessCommand {
    ProcessCommand::new(std::env::current_exe().unwrap(), std::env::temp_dir()).env(MODE, mode)
}

/// A file name no other test run uses.
fn unique_file(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("seshat-{name}-{}-{nanos}", std::process::id()))
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Waits until the heartbeat file grows: the grandchild is alive.
async fn wait_for_heartbeat(path: &Path) {
    let started = Instant::now();
    while size(path) == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the grandchild never started"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The heartbeat file stops growing: the grandchild is dead.
fn assert_heartbeat_stopped(path: &Path) {
    std::thread::sleep(Duration::from_millis(500));
    let before = size(path);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(size(path), before, "the grandchild is still running");
    let _ = std::fs::remove_file(path);
}

fn a_non_zero_exit_is_an_outcome_with_both_streams() {
    let command = helper_command("print").env(BYTES, "12").env(EXIT, "3");
    let output = block_on(run(&command, &CancellationToken::new())).unwrap();
    assert_eq!(output.outcome, Outcome::Exited { code: Some(3) });
    assert!(!output.success());
    assert_eq!(output.stdout, "012345678901");
    assert_eq!(output.stderr, "warning");
    assert_eq!((output.stdout_omitted, output.stderr_omitted), (0, 0));
}

fn long_output_is_truncated_and_says_so() {
    let command = helper_command("print").env(BYTES, "200000").output_limit(1000);
    let output = block_on(run(&command, &CancellationToken::new())).unwrap();
    assert!(output.success());
    assert_eq!(output.stdout_omitted, 199_000);
    let expected = format!(
        "{}\n[... 199000 bytes omitted ...]\n{}",
        "0123456789".repeat(50),
        "0123456789".repeat(50)
    );
    assert_eq!(output.stdout, expected);
}

fn stdin_is_written_then_closed() {
    let command = helper_command("echo").stdin("line one\nline two\n");
    let output = block_on(run(&command, &CancellationToken::new())).unwrap();
    assert!(output.success());
    assert_eq!(output.stdout, "line one\nline two\n");
}

fn only_allow_listed_variables_are_inherited() {
    // Cargo sets `CARGO_PKG_NAME` for this test process; it is not in the default allow-list.
    assert!(std::env::var("CARGO_PKG_NAME").is_ok());
    let names = |command: ProcessCommand| {
        let output = block_on(run(&command, &CancellationToken::new())).unwrap();
        output.stdout.lines().map(str::to_uppercase).collect::<Vec<_>>()
    };
    let default = names(helper_command("env").env("SESHAT_SET_BY_CALLER", "1"));
    assert!(default.contains(&"PATH".to_owned()), "{default:?}");
    assert!(default.contains(&"SESHAT_SET_BY_CALLER".to_owned()), "{default:?}");
    assert!(!default.contains(&"CARGO_PKG_NAME".to_owned()), "{default:?}");

    let allowed = if cfg!(windows) {
        "cargo_pkg_name"
    } else {
        "CARGO_PKG_NAME"
    };
    let custom = names(helper_command("env").inherit_env([allowed]));
    assert!(custom.contains(&"CARGO_PKG_NAME".to_owned()), "{custom:?}");
    assert!(!custom.contains(&"PATH".to_owned()), "{custom:?}");
}

fn a_timeout_kills_the_command() {
    let command = helper_command("sleep").timeout(Duration::from_millis(500));
    let started = Instant::now();
    let output = block_on(run(&command, &CancellationToken::new())).unwrap();
    assert_eq!(output.outcome, Outcome::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
}

fn cancel_kills_a_child_of_a_child() {
    let file = unique_file("cancel");
    let command = helper_command("grandchild").env(FILE, &file);
    let cancel = CancellationToken::new();
    let error = block_on(async {
        let canceller = {
            let cancel = cancel.clone();
            let file = file.clone();
            async move {
                wait_for_heartbeat(&file).await;
                cancel.cancel();
            }
        };
        let (result, ()) = tokio::join!(run(&command, &cancel), canceller);
        result.unwrap_err()
    });
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_heartbeat_stopped(&file);
}

fn dropping_the_call_kills_the_tree() {
    let file = unique_file("drop");
    let command = helper_command("grandchild").env(FILE, &file);
    block_on(async {
        let cancel = CancellationToken::new();
        let call = run(&command, &cancel);
        tokio::pin!(call);
        tokio::select! {
            _ = &mut call => panic!("the command was meant to keep running"),
            () = wait_for_heartbeat(&file) => {}
        }
        // The call's future is dropped here, as when a tool call is abandoned.
    });
    assert_heartbeat_stopped(&file);
}

fn what_a_command_leaves_running_is_killed_when_it_exits() {
    let file = unique_file("leftover");
    let command = helper_command("grandchild-then-exit").env(FILE, &file);
    let started = Instant::now();
    let output = block_on(async {
        let output = run(&command, &CancellationToken::new()).await.unwrap();
        // The grandchild had time to start before the tree was killed, or it never did: both leave nothing running.
        output
    });
    assert!(output.success());
    // The grandchild held the output pipe open; killing it is what let the call end this soon.
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert_heartbeat_stopped(&file);
}

fn a_missing_program_is_a_tool_error() {
    let command = ProcessCommand::new("seshat-no-such-program-xyz", std::env::temp_dir());
    let error = block_on(run(&command, &CancellationToken::new())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Tool);
    assert!(
        error
            .message()
            .starts_with("`seshat-no-such-program-xyz` could not be started"),
        "{}",
        error.message()
    );
}
