//! `seshat-sandboxd pipes` (23.8h) against a PowerShell script standing for a browser: it reads the two handles named on
//! its command line, answers on one what it heard on the other, and starts a process of its own.
#![cfg(windows)]

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BROWSER: &str = r#"
$pipes = ($args | Where-Object { $_ -like '--remote-debugging-io-pipes=*' }) -replace '^[^=]*=', ''
$read, $write = $pipes -split ','
function Open-Pipe($value, $access) {
    $handle = New-Object Microsoft.Win32.SafeHandles.SafeFileHandle([IntPtr][long]$value, $false)
    New-Object System.IO.FileStream($handle, $access, 1, $false)
}
$in = Open-Pipe $read ([System.IO.FileAccess]::Read)
$out = Open-Pipe $write ([System.IO.FileAccess]::Write)
$heard = New-Object System.Collections.Generic.List[byte]
while (($byte = $in.ReadByte()) -gt 0) { $heard.Add($byte) }
# A browser's own output must not reach the pipe of its answers.
Write-Output 'printed on standard output'
$own = Start-Process -PassThru -WindowStyle Hidden -FilePath ping.exe -ArgumentList '-n', '120', '127.0.0.1'
$answer = [Text.Encoding]::UTF8.GetBytes("heard $([Text.Encoding]::UTF8.GetString($heard.ToArray())); own $($own.Id)`0")
$out.Write($answer, 0, $answer.Length)
$out.Flush()
# Until the caller closes its end.
$null = $in.ReadByte()
exit 7
"#;

fn script() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("browser-{}.ps1", std::process::id()));
    std::fs::write(&path, BROWSER).unwrap();
    path
}

/// The sidecar started on the script, which has been told `hello` and has answered: the sidecar and the process the
/// script started.
fn started() -> (Child, u32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_seshat-sandboxd"))
        .args(["pipes", "powershell.exe", "-NoProfile"])
        .args(["-ExecutionPolicy", "Bypass", "-File"])
        .arg(script())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(b"hello\0").unwrap();
    let mut answer = Vec::new();
    let mut byte = [0_u8; 1];
    let out = child.stdout.as_mut().unwrap();
    while out.read(&mut byte).unwrap() == 1 && byte[0] != 0 {
        answer.push(byte[0]);
    }
    let answer = String::from_utf8(answer).unwrap();
    let own = answer
        .strip_prefix("heard hello; own ")
        .unwrap_or_else(|| panic!("the pipes carried something else: {answer:?}"));
    let own = own.parse().unwrap();
    (child, own)
}

fn running(pid: u32) -> bool {
    let listed = Command::new("tasklist.exe")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout).contains("PING")
}

fn ends(pid: u32) -> bool {
    let asked = Instant::now();
    while asked.elapsed() < Duration::from_secs(15) {
        if !running(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

#[test]
fn a_browser_speaks_on_the_callers_pipes_and_the_command_ends_as_it_does() {
    let (mut child, own) = started();
    assert!(running(own));
    // The caller closes its end: the browser ends, then the command with its code, then what the browser started.
    drop(child.stdin.take());
    let mut rest = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty(), "{}", String::from_utf8_lossy(&rest));
    assert_eq!(child.wait().unwrap().code(), Some(7));
    assert!(ends(own), "a process the browser started outlived it");
}

#[test]
fn killing_the_command_ends_the_browser_and_what_it_started() {
    let (mut child, own) = started();
    assert!(running(own));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        ends(own),
        "a process the browser started outlived the command"
    );
}

#[test]
fn the_command_needs_a_browser() {
    let output = Command::new(env!("CARGO_BIN_EXE_seshat-sandboxd"))
        .arg("pipes")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage: pipes"));
}
