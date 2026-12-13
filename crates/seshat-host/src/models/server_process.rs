//! The host's own servers (`llama-server` for the chat and for titles), started so that they end with the host
//! however the host ends (14.9d3b).
//!
//! A server started as a plain child outlives a host that is ended abruptly (its window closed by the system, the
//! process killed): ten were found left behind on one machine, holding memory and the graphics card. Here it is
//! started through `process-wrap`, as the shell tools are: on Windows in a job object the system ends when its last
//! handle closes, which the host's end closes; on Unix in its own process group, ended when the host drops it (an
//! abrupt end of the host is not covered there).

use std::io;
use std::process::ExitStatus;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};

/// A server process of the host. Dropping it ends the server.
#[derive(Debug)]
pub(crate) struct ServerProcess {
    child: Box<dyn ChildWrapper>,
}

impl ServerProcess {
    /// Starts `command` (its program, arguments and output set) tied to the host, with no console window.
    ///
    /// # Errors
    /// The program cannot be started.
    pub(crate) fn spawn(command: tokio::process::Command) -> io::Result<Self> {
        let mut wrapped = CommandWrap::from(command);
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
        Ok(Self {
            child: wrapped.spawn()?,
        })
    }

    /// How the server ended, if it has.
    ///
    /// # Errors
    /// Its state cannot be read.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// The server's process id, while it runs.
    #[cfg(test)]
    pub(crate) fn id(&self) -> Option<u32> {
        self.child.id()
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        // The job (Windows) or the kill-on-drop (Unix) ends it too; asked here so that it ends at once.
        let _ = self.child.start_kill();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use sysinfo::{Pid, ProcessStatus, ProcessesToUpdate, System};

    use super::ServerProcess;

    /// Set in the copy of this test binary that plays the host.
    const AS_HOST: &str = "SESHAT_TEST_PLAY_HOST";

    /// A program that runs for ten minutes and needs nothing: the stand-in for `llama-server`.
    fn long_running() -> tokio::process::Command {
        let mut command = if cfg!(windows) {
            let mut ping = tokio::process::Command::new("ping");
            ping.args(["-n", "600", "127.0.0.1"]);
            ping
        } else {
            let mut sleep = tokio::process::Command::new("sleep");
            sleep.arg("600");
            sleep
        };
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    /// [`long_running`], started as the host starts the model server.
    fn guarded_long_running() -> tokio::process::Command {
        let mut command = if cfg!(windows) {
            tokio::process::Command::from(seshat_tools_process::process::guarded("ping"))
        } else {
            tokio::process::Command::from(seshat_tools_process::process::guarded("sleep"))
        };
        if cfg!(windows) {
            command.args(["-n", "600", "127.0.0.1"]);
        } else {
            command.arg("600");
        }
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    fn alive(pid: u32) -> bool {
        let pid = Pid::from_u32(pid);
        let mut system = System::new().unwrap();
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        // A zombie has ended: it is only waiting for its parent to collect it, which a test that blocks its thread
        // while it looks does not let the runtime do.
        system
            .process(pid)
            .is_some_and(|process| process.status() != ProcessStatus::Zombie)
    }

    fn ends_within(pid: u32, limit: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if !alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    #[tokio::test]
    async fn a_server_ends_when_the_host_drops_it() {
        let server = ServerProcess::spawn(long_running()).unwrap();
        let pid = server.id().unwrap();
        assert!(alive(pid));
        drop(server);
        assert!(ends_within(pid, Duration::from_secs(10)), "the server {pid} still runs");
    }

    /// The case that left servers behind: the host ended abruptly, with no code of its own run. On Windows a job object
    /// ends the server; on Unix the guard of `seshat_tools_process::process::guarded` does, within a second or two.
    #[cfg(any(windows, unix))]
    #[test]
    fn a_server_ends_when_its_host_is_killed() {
        if std::env::var_os(AS_HOST).is_some() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let server = ServerProcess::spawn(guarded_long_running()).unwrap();
                // A line of its own: the test harness prints its own lines without an end.
                println!("\nserver-pid {}", server.id().unwrap());
                std::io::stdout().flush().unwrap();
                std::future::pending::<()>().await;
            });
            return;
        }
        let mut host = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "models::server_process::tests::a_server_ends_when_its_host_is_killed",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(AS_HOST, "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
        let pid: u32 = loop {
            let line = lines.next().expect("the host printed its server").unwrap();
            if let Some(pid) = line.trim().strip_prefix("server-pid ") {
                break pid.parse().unwrap();
            }
        };
        drop(lines);
        assert!(alive(pid), "the server {pid} runs while its host does");
        // As the system ends a process: no code of the host runs.
        host.kill().unwrap();
        host.wait().unwrap();
        let ended = ends_within(pid, Duration::from_secs(10));
        if !ended {
            // Stopped here, so that a failure does not leave it running (it holds the test's output open).
            let mut system = System::new().unwrap();
            let pid = Pid::from_u32(pid);
            system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
            if let Some(process) = system.process(pid) {
                process.kill();
            }
        }
        assert!(ended, "the server {pid} outlived its killed host");
    }
}
