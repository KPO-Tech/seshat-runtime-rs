//! The shell tool. One test swaps the shell for this very binary, which then prints the arguments it was given: the
//! script must arrive as one unchanged argument. The others run a real shell: the detected one, and on Windows
//! Windows PowerShell too.
//!
//! It has no test harness (`harness = false` in `Cargo.toml`): `main` either plays the shell or runs the tests.

// Test code: printing the results is its job, and failing loudly is what a test does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::panic::AssertUnwindSafe;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolOutput, Typed};
use seshat_tools_process::shell::{Bash, Shell, ShellKind};

const PRINT_ARGV: &str = "--seshat-print-argv";

/// A test that runs with a given shell.
type ShellTest = fn(&Shell);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(PRINT_ARGV) {
        println!("{}", serde_json::to_string(&args[2..]).unwrap());
        return ExitCode::SUCCESS;
    }
    let mut shells = vec![Shell::detect()];
    if cfg!(windows) && shells[0].kind != ShellKind::PowerShell {
        shells.push(Shell::powershell("powershell.exe"));
    }
    let plain: &[(&str, fn())] = &[
        (
            "the_script_is_one_unchanged_argument",
            the_script_is_one_unchanged_argument,
        ),
        ("the_name_follows_the_shell", the_name_follows_the_shell),
    ];
    let with_shell: &[(&str, ShellTest)] = &[
        ("output_and_exit_code", output_and_exit_code),
        (
            "a_failing_script_is_an_error_with_its_stderr",
            a_failing_script_is_an_error_with_its_stderr,
        ),
        ("it_runs_in_the_working_directory", it_runs_in_the_working_directory),
        (
            "the_timeout_is_capped_and_stops_the_command",
            the_timeout_is_capped_and_stops_the_command,
        ),
    ];
    let filter = args.iter().skip(1).find(|arg| !arg.starts_with('-'));
    let selected = |name: &str| filter.is_none_or(|filter| name.contains(filter.as_str()));
    let mut failed = 0;
    let mut report = |name: String, result: std::thread::Result<()>| {
        println!("test {name} ... {}", if result.is_ok() { "ok" } else { "FAILED" });
        failed += usize::from(result.is_err());
    };
    for (name, test) in plain {
        if selected(name) {
            report((*name).to_owned(), std::panic::catch_unwind(AssertUnwindSafe(test)));
        }
    }
    for shell in &shells {
        for (name, test) in with_shell {
            if selected(name) {
                let label = format!("{name} [{}]", shell.program.display());
                report(label, std::panic::catch_unwind(AssertUnwindSafe(|| test(shell))));
            }
        }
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

fn call(tool: Bash, dir: &std::path::Path, input: Value) -> ToolOutput {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let tool = Typed::new(tool);
    let ctx = ToolContext::new(dir, CancellationToken::new());
    let output = runtime.block_on(tool.call(input, &ctx));
    runtime.shutdown_background();
    output
}

fn the_script_is_one_unchanged_argument() {
    let mut shell = Shell::posix(std::env::current_exe().unwrap());
    shell.args = vec![PRINT_ARGV.into()];
    let script = r#"echo "a b" 'c'; rm -rf / && $(whoami) `id` | tee x > y 2>&1 %PATH% $env:HOME \" \\ é"#;
    let output = call(Bash::new(shell), &std::env::temp_dir(), json!({"command": script}));
    let text = output.text_content();
    let printed = text.lines().nth(1).unwrap_or_default();
    let received: Vec<String> = serde_json::from_str(printed).unwrap_or_else(|_| panic!("{text}"));
    assert_eq!(received, [script], "the shell got these arguments: {received:?}");
}

fn the_name_follows_the_shell() {
    assert_eq!(Typed::new(Bash::new(Shell::posix("/bin/bash"))).spec().name, "bash");
    let powershell = Typed::new(Bash::new(Shell::powershell("pwsh")));
    assert_eq!(powershell.spec().name, "powershell");
    assert!(powershell.spec().description.contains("PowerShell script (pwsh)"));
    let empty = call(
        Bash::new(Shell::posix("sh")),
        &std::env::temp_dir(),
        json!({"command": "  "}),
    );
    assert_eq!(empty.text_content(), "`command` is empty");
}

fn output_and_exit_code(shell: &Shell) {
    let output = call(
        Bash::new(shell.clone()),
        &std::env::temp_dir(),
        json!({"command": "echo hello"}),
    );
    assert!(!output.is_error, "{}", output.text_content());
    assert_eq!(output.text_content(), "exit code 0\nhello");
}

fn a_failing_script_is_an_error_with_its_stderr(shell: &Shell) {
    let script = match shell.kind {
        ShellKind::PowerShell => "[Console]::Error.WriteLine('bad thing'); exit 3",
        _ => "echo bad thing >&2; exit 3",
    };
    let output = call(
        Bash::new(shell.clone()),
        &std::env::temp_dir(),
        json!({"command": script}),
    );
    assert!(output.is_error);
    assert_eq!(output.text_content(), "exit code 3\n[stderr]\nbad thing");
}

fn it_runs_in_the_working_directory(shell: &Shell) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("marker-file.txt"), "x").unwrap();
    let script = match shell.kind {
        ShellKind::PowerShell => "Get-ChildItem -Name",
        _ => "ls",
    };
    let output = call(Bash::new(shell.clone()), dir.path(), json!({"command": script}));
    assert!(
        output.text_content().contains("marker-file.txt"),
        "{}",
        output.text_content()
    );
}

fn the_timeout_is_capped_and_stops_the_command(shell: &Shell) {
    let mut tool = Bash::new(shell.clone());
    tool.max_timeout = Duration::from_secs(1);
    let script = match shell.kind {
        ShellKind::PowerShell => "Start-Sleep -Seconds 20",
        _ => "sleep 20",
    };
    let started = std::time::Instant::now();
    let output = call(
        tool,
        &std::env::temp_dir(),
        json!({"command": script, "timeout_secs": 60}),
    );
    assert!(output.is_error);
    assert!(
        output.text_content().starts_with("timed out after 1 s"),
        "{}",
        output.text_content()
    );
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}
