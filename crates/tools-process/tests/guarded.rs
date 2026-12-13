//! `process::guarded` (14.23e): the program keeps its arguments, its output and its exit status.
#![cfg(unix)]

use seshat_tools_process::process::guarded;

#[test]
fn the_program_gets_its_arguments_as_they_are_and_its_exit_status_is_kept() {
    // Spaces, quotes, `$` and a leading dash reach the program untouched: the shell is given them as arguments, never
    // as text to read.
    let tricky = "a b 'c' \"d\" $HOME `x` ; -n";
    let output = guarded("printf").arg("%s").arg(tricky).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), tricky);

    let status = guarded("sh").args(["-c", "exit 7"]).status().unwrap();
    assert_eq!(status.code(), Some(7), "the program took the shell's place");
}

#[test]
fn a_program_that_is_not_there_fails_to_start_as_it_would_without_the_guard() {
    let error = guarded("seshat-no-such-program").status().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}
