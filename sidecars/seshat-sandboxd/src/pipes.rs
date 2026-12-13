//! `seshat-sandboxd pipes <browser> <arguments>...` (23.8h): starts a browser that speaks the DevTools protocol over two
//! pipes its caller holds, so that it listens on no port, which any program of the machine, a confined command included,
//! could drive.
//!
//! The caller gives the pipes as this program's standard input (what the browser reads) and output (what it writes).
//! The standard library gives a child nothing else than its three standard handles, and the browser reads neither of
//! those: it is told the two handles' values, `--remote-debugging-io-pipes=<read>,<write>`, and inherits them. The
//! browser lives in a job that ends with this program, and this program ends as the browser does.

// Handle calls only: each handle is one of this process's own standard ones.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::process::{Command, Stdio};

use crate::process::Job;

const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;

#[link(name = "kernel32")]
extern "system" {
    fn SetHandleInformation(object: *mut c_void, mask: u32, flags: u32) -> i32;
}

/// Starts `browser` with `arguments` on the pipes of this process's input and output, waits for it, and gives its exit
/// code.
pub fn run(args: &[String]) -> io::Result<i32> {
    let Some((browser, arguments)) = args.split_first() else {
        return Err(io::Error::other("usage: pipes <browser> [arguments...]"));
    };
    let (read, write) = (io::stdin().as_raw_handle(), io::stdout().as_raw_handle());
    for pipe in [read, write] {
        inherited(pipe)?;
    }
    // The job first, with this process in it: what the browser starts is in it from its first instant, and all of it
    // ends when this process does, which holds the job's only handle.
    Job::ending_with_its_handle()?.assign_current()?;
    let mut child = Command::new(browser)
        .args(arguments)
        // Handle values are the same in the child that inherits them.
        .arg(format!(
            "--remote-debugging-io-pipes={},{}",
            value(read),
            value(write)
        ))
        // Nothing the browser prints may reach the pipe of its answers; its errors are the caller's to read.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|err| io::Error::other(format!("could not start {browser}: {err}")))?;
    let status = child.wait()?;
    Ok(status.code().unwrap_or(1))
}

/// Lets a child inherit `handle`, one of this process's standard handles.
fn inherited(handle: RawHandle) -> io::Result<()> {
    if handle.is_null() {
        return Err(io::Error::other(
            "pipes needs a standard input and a standard output: the browser's two pipes",
        ));
    }
    // SAFETY: the handle is this process's own standard handle, open for its whole life; the call changes its flags
    // only.
    let done = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A handle as a number, as the browser reads it from its command line.
fn value(handle: RawHandle) -> usize {
    handle as usize
}
