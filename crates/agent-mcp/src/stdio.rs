//! A server started as a child process: one JSON message per line on its stdin and stdout.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use seshat_core_types::{Error, ErrorKind};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::runtime::Handle;
use tokio::sync::Mutex;

use crate::transport::{Transport, TransportFuture};

/// How long a server is given to end once its input is closed, before it is killed. The browser server measured for
/// 23.8i took at most 2.1 s; the app that starts this program kills it 5 s after telling it to stop.
const EXIT_GRACE: Duration = Duration::from_secs(3);

/// How to start a server.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StdioCommand {
    /// The program. On Windows a `.cmd` script (such as `npx`) needs its full name, `npx.cmd`.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// Variables set on top of the inherited environment.
    pub env: Vec<(String, String)>,
    /// The directory it starts in; default: the current one.
    pub working_dir: Option<PathBuf>,
}

impl StdioCommand {
    /// Runs `program` with no argument.
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            working_dir: None,
        }
    }

    /// Adds an argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Sets a variable for the server.
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// Sets the directory it starts in.
    #[must_use]
    pub fn working_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }
}

/// The connection to a child process. Its stderr is discarded.
///
/// The process is ended as MCP says: its input is closed, it is given 3 s to end by itself, then it is killed.
/// [`Transport::close`] does so and waits; dropping the transport does so in the background. Where the runtime goes
/// away before the process does, it is killed.
#[derive(Debug)]
pub struct StdioTransport {
    /// `None` once the process is over.
    child: Mutex<Option<Child>>,
    /// `None` once it is closed.
    stdin: Mutex<Option<ChildStdin>>,
    /// `None` only while the transport is dropped.
    stdout: Mutex<Option<BufReader<ChildStdout>>>,
}

impl StdioTransport {
    /// Starts `command`.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unavailable`] when the program cannot be started.
    pub fn spawn(command: &StdioCommand) -> seshat_core_types::Result<Self> {
        let mut process = Command::new(&command.program);
        process
            .args(&command.args)
            .envs(command.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Some(dir) = &command.working_dir {
            process.current_dir(dir);
        }
        let mut child = process.spawn().map_err(|error| {
            Error::new(
                ErrorKind::Unavailable,
                format!(
                    "the MCP server `{}` could not start: {error}",
                    command.program.display()
                ),
            )
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Error::new(
                ErrorKind::Unavailable,
                "the MCP server has no stdin or stdout",
            ));
        };
        Ok(Self {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(Some(stdin)),
            stdout: Mutex::new(Some(BufReader::new(stdout))),
        })
    }
}

impl Transport for StdioTransport {
    fn send(&self, message: Value) -> TransportFuture<'_, ()> {
        Box::pin(async move {
            let mut line = message.to_string();
            line.push('\n');
            let mut stdin = self.stdin.lock().await;
            let Some(stdin) = stdin.as_mut() else {
                return Err(crate::closed("the MCP server's input is closed"));
            };
            stdin.write_all(line.as_bytes()).await.map_err(|error| gone(&error))?;
            stdin.flush().await.map_err(|error| gone(&error))
        })
    }

    fn receive(&self) -> TransportFuture<'_, Option<Value>> {
        Box::pin(async move {
            let mut stdout = self.stdout.lock().await;
            let Some(stdout) = stdout.as_mut() else {
                return Ok(None);
            };
            let mut line = String::new();
            loop {
                line.clear();
                if stdout.read_line(&mut line).await.map_err(|error| gone(&error))? == 0 {
                    return Ok(None);
                }
                // A line that is not a JSON object (a banner, a stray log) is skipped.
                if let Ok(message @ Value::Object(_)) = serde_json::from_str::<Value>(line.trim()) {
                    return Ok(Some(message));
                }
            }
        })
    }

    fn close(&self) -> TransportFuture<'_, ()> {
        Box::pin(async move {
            let mut slot = self.child.lock().await;
            let Some(child) = slot.as_mut() else { return Ok(()) };
            // Closing the input waits for a message being written, which a server that reads nothing never takes: that
            // wait is part of the time given.
            let by_itself = async {
                self.stdin.lock().await.take();
                child.wait().await
            };
            if tokio::time::timeout(EXIT_GRACE, by_itself).await.is_err() {
                child.kill().await.map_err(|error| gone(&error))?;
            }
            *slot = None;
            Ok(())
        })
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        let Some(child) = self.child.get_mut().take() else {
            return;
        };
        drop(self.stdin.get_mut().take());
        let stdout = self.stdout.get_mut().take();
        // With no runtime to wait in, the process is dropped here, which kills it.
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(end(child, stdout));
        }
    }
}

/// Waits for a process whose input is closed, reading what it still says so that it is not held back, and kills it
/// once its time is up. Dropped with the runtime, it kills the process too.
async fn end(mut child: Child, stdout: Option<BufReader<ChildStdout>>) {
    let said = async {
        if let Some(mut stdout) = stdout {
            let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
        }
        // Its end, not that of its output, which what it started may keep open.
        std::future::pending::<()>().await;
    };
    let by_itself = async {
        tokio::select! {
            _ = child.wait() => {}
            () = said => {}
        }
    };
    if tokio::time::timeout(EXIT_GRACE, by_itself).await.is_err() {
        let _ = child.kill().await;
    }
}

fn gone(error: &std::io::Error) -> Error {
    crate::closed(&format!("the MCP server's pipe failed: {error}"))
}
