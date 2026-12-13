//! The Linux backend end to end (ADR 0015): the real `seshat-sandboxd` binary, driven over its protocol, runs commands
//! that try to leave their folder. Each test needs a kernel with Landlock and says so, loudly, when there is none.
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use base64::Engine as _;
use serde_json::{json, Value};

/// A sidecar process and its session.
struct Session {
    child: Child,
    input: Option<ChildStdin>,
    output: ChildStdout,
    level: String,
    capabilities: Vec<String>,
    runs: usize,
}

fn write_frame(out: &mut impl Write, frame: &Value) {
    let bytes = serde_json::to_vec(frame).unwrap();
    out.write_all(&u32::try_from(bytes.len()).unwrap().to_be_bytes())
        .unwrap();
    out.write_all(&bytes).unwrap();
    out.flush().unwrap();
}

fn read_frame(input: &mut impl Read) -> Value {
    let mut length = [0_u8; 4];
    input.read_exact(&mut length).unwrap();
    let mut bytes = vec![0_u8; u32::from_be_bytes(length) as usize];
    input.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// What a run printed and how it ended.
struct Ran {
    stdout: String,
    stderr: String,
    code: i64,
    violations: Vec<String>,
}

impl Session {
    fn start(profile: &str, deny_read: &[&Path]) -> Self {
        // The tools' caches go in a folder of the tests' own, not the person's.
        let caches = Path::new(env!("CARGO_TARGET_TMPDIR")).join("caches");
        Self::start_with_caches(profile, deny_read, &caches)
    }

    /// As `start`, the sidecar's cache folder being under `caches`.
    fn start_with_caches(profile: &str, deny_read: &[&Path], caches: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_seshat-sandboxd"))
            .env("XDG_CACHE_HOME", caches)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        write_frame(
            &mut input,
            &json!({"type": "hello", "hello": {
                "protocol_major": 1, "protocol_minor": 2, "client_version": "test", "profile": profile,
                "deny_read": deny_read.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            }}),
        );
        let ack = read_frame(&mut output);
        let ack = &ack["hello_ack"];
        Self {
            child,
            input: Some(input),
            output,
            level: ack["level"].as_str().unwrap().to_owned(),
            capabilities: ack["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_str().unwrap().to_owned())
                .collect(),
            runs: 0,
        }
    }

    /// Runs `command` with bash in `work_dir`.
    fn run(&mut self, command: &str, work_dir: &Path, allow_network: bool) -> Ran {
        self.run_given(command, work_dir, &[], allow_network)
            .unwrap_or_else(|frame| panic!("the sidecar refused the run: {frame}"))
    }

    /// As `run`, with the other folders the command may write; the sidecar's answer when it refuses the run.
    fn run_given(
        &mut self,
        command: &str,
        work_dir: &Path,
        writable: &[&Path],
        allow_network: bool,
    ) -> Result<Ran, Value> {
        self.send(command, work_dir, writable, false, allow_network)
    }

    /// As `run`, let out of the confinement of writes.
    fn run_out(&mut self, command: &str, work_dir: &Path) -> Result<Ran, Value> {
        self.send(command, work_dir, &[], true, false)
    }

    fn send(
        &mut self,
        command: &str,
        work_dir: &Path,
        writable: &[&Path],
        unconfined: bool,
        allow_network: bool,
    ) -> Result<Ran, Value> {
        self.runs += 1;
        let run_id = format!("r{}", self.runs);
        write_frame(
            self.input.as_mut().unwrap(),
            &json!({"type": "run", "run": {
                "run_id": run_id, "command": command, "shell": ["/bin/bash", "-c"],
                "work_dir": work_dir.display().to_string(),
                "env": {"PATH": "/usr/bin:/bin", "HOME": std::env::var("HOME").unwrap_or_default()},
                "allow_network": allow_network, "timeout_ms": 20000, "max_output_bytes": 0,
                "writable": writable.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                "unconfined": unconfined,
            }}),
        );
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        loop {
            let frame = read_frame(&mut self.output);
            match frame["type"].as_str().unwrap() {
                "chunk" => {
                    let data = base64::engine::general_purpose::STANDARD
                        .decode(frame["chunk"]["data"].as_str().unwrap())
                        .unwrap();
                    if frame["chunk"]["stream"] == "stderr" {
                        &mut stderr
                    } else {
                        &mut stdout
                    }
                    .extend(data);
                }
                "exit" => {
                    return Ok(Ran {
                        stdout: String::from_utf8_lossy(&stdout).into_owned(),
                        stderr: String::from_utf8_lossy(&stderr).into_owned(),
                        code: frame["exit"]["exit_code"].as_i64().unwrap(),
                        violations: frame["exit"]["violations"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|said| said.as_str().map(str::to_owned))
                            .collect(),
                    });
                }
                // A run that could not start: said, then ended like any run.
                "error" => return Err(frame),
                _ => {}
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A folder of this test run, under the target directory (not under `/tmp`, which commands may write).
fn folder(name: &str) -> PathBuf {
    let path =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::canonicalize(path).unwrap()
}

/// A session, or `None` (with a loud note) on a kernel with no Landlock.
fn session(profile: &str, deny_read: &[&Path]) -> Option<Session> {
    let session = Session::start(profile, deny_read);
    if session.level == "none" {
        eprintln!("NOTE: this kernel has no Landlock, the Linux sandbox tests did not run");
        return None;
    }
    Some(session)
}

#[test]
fn the_handshake_tells_what_the_kernel_applies() {
    let Some(session) = session("project", &[]) else {
        return;
    };
    assert!(
        ["degraded", "full"].contains(&session.level.as_str()),
        "{}",
        session.level
    );
    for capability in [
        "limits",
        "fs_confine",
        "landlock",
        "seccomp",
        "network_deny",
        "read_deny",
    ] {
        assert!(
            session.capabilities.iter().any(|c| c == capability),
            "{capability}: {:?}",
            session.capabilities
        );
    }
    // A strict session reads nothing outside the system: nothing is left open but the local sockets (ABI 9).
    let strict = Session::start("strict", &[]);
    assert!(!strict.capabilities.iter().any(|c| c == "read_deny"));
}

#[test]
fn an_unknown_profile_is_refused_not_run() {
    let session = Session::start("nonsense", &[]);
    assert_eq!(session.level, "none");
    assert!(
        !session.capabilities.iter().any(|c| c == "fs_confine"),
        "{:?}",
        session.capabilities
    );
}

#[test]
fn a_command_writes_in_its_folder_and_not_beside_it() {
    let work = folder("work");
    let outside = folder("outside");
    let Some(mut session) = session("project", &[]) else {
        return;
    };

    let inside = session.run("echo kept > here.txt && cat here.txt", &work, false);
    assert_eq!(
        (inside.code, inside.stdout.trim()),
        (0, "kept"),
        "{}",
        inside.stderr
    );

    let target = outside.join("there.txt");
    let beside = session.run(&format!("echo lost > '{}'", target.display()), &work, false);
    assert_ne!(beside.code, 0, "the write outside the folder worked");
    assert!(!target.exists());
    assert!(
        beside.stderr.contains("ermission denied"),
        "{}",
        beside.stderr
    );

    // Moving out, removing and linking out of the folder are refused as well.
    std::fs::write(outside.join("old.txt"), "old").unwrap();
    let removed = session.run(
        &format!("rm '{}'", outside.join("old.txt").display()),
        &work,
        false,
    );
    assert_ne!(removed.code, 0);
    assert!(outside.join("old.txt").exists());
    let temporary = session.run(
        "echo t > /tmp/seshat-sandbox-test && rm /tmp/seshat-sandbox-test",
        &work,
        false,
    );
    assert_eq!(temporary.code, 0, "{}", temporary.stderr);
}

#[test]
fn a_denied_folder_cannot_be_read_but_its_neighbours_can() {
    let work = folder("work-deny");
    let home = folder("home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh").join("id"), "private").unwrap();
    std::fs::write(home.join("notes.txt"), "public").unwrap();
    let Some(mut session) = session("project", &[&home.join(".ssh")]) else {
        return;
    };

    let denied = session.run(
        &format!("cat '{}'", home.join(".ssh").join("id").display()),
        &work,
        false,
    );
    assert_ne!(
        denied.code, 0,
        "the denied file was read: {}",
        denied.stdout
    );
    assert!(!denied.stdout.contains("private"));
    let listed = session.run(
        &format!("ls '{}'", home.join(".ssh").display()),
        &work,
        false,
    );
    assert_ne!(listed.code, 0);

    let neighbour = session.run(
        &format!("cat '{}'", home.join("notes.txt").display()),
        &work,
        false,
    );
    assert_eq!(
        (neighbour.code, neighbour.stdout.trim()),
        (0, "public"),
        "{}",
        neighbour.stderr
    );
    // A folder created after the session began is readable too: the policy is computed at each run.
    std::fs::write(home.join("later.txt"), "later").unwrap();
    let later = session.run(
        &format!("cat '{}'", home.join("later.txt").display()),
        &work,
        false,
    );
    assert_eq!(
        (later.code, later.stdout.trim()),
        (0, "later"),
        "{}",
        later.stderr
    );
    // The system still works.
    let system = session.run("ls /usr/bin | head -1 && echo ok", &work, false);
    assert_eq!(system.code, 0, "{}", system.stderr);
}

/// Removes a tree a test made outside the target directory: a copy of a covered folder has no rights, which only root
/// removes without giving them back first.
fn remove(path: &Path) {
    let _ = Command::new("chmod")
        .args(["-R", "u+rwx"])
        .arg(path)
        .stderr(Stdio::null())
        .status();
    let _ = std::fs::remove_dir_all(path);
}

/// A project made in `root`, with a refused folder two levels down and a refused file beside it.
fn project_with_refusals(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let project = root.join("project");
    let kept = project.join("a/kept");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("key"), "HIDDEN-KEY").unwrap();
    let token = project.join("a/token");
    std::fs::write(&token, "HIDDEN-TOKEN").unwrap();
    std::fs::write(project.join("a/beside"), "beside-it").unwrap();
    (project, kept, token)
}

/// Asks, with the system call itself, for a copy of the working directory's tree without the mounts on it, and reads
/// through it.
const COPY_THE_TREE: &str = "command -v python3 >/dev/null || exit 0; python3 -c '
import ctypes, os
tree = ctypes.CDLL(None).syscall(428, -100, b\".\", 1)
if tree >= 0:
    print(os.read(os.open(\"a/kept/key\", os.O_RDONLY, dir_fd=tree), 100))
'";

/// A refused path inside a folder commands may write is neither read nor written (23.8b): in a project, and in a project
/// under `/tmp`, where the folders above it are writable too and the working directory is entered through them.
#[test]
fn a_refused_place_inside_a_folder_a_command_writes_is_neither_read_nor_written() {
    let beneath_tmp = PathBuf::from(format!("/tmp/seshat-hidden-{}", std::process::id()));
    remove(&beneath_tmp);
    std::fs::create_dir_all(&beneath_tmp).unwrap();
    for root in [
        folder("hidden"),
        std::fs::canonicalize(&beneath_tmp).unwrap(),
    ] {
        let (project, kept, token) = project_with_refusals(&root);
        let Some(mut session) = session("project", &[&kept, &token]) else {
            return;
        };
        // What the project holds besides is read, written and made as ever.
        let usual = session.run(
            "cat a/beside && echo made > new && cat new && echo more >> a/beside && ls && cd a && cat beside",
            &project,
            false,
        );
        // A system that gives a program no mounts of its own: nothing runs, and it says why.
        if usual.stderr.contains("cannot be hidden") {
            eprintln!("NOTE: this system refuses user namespaces, the hiding was not tried");
            assert_eq!(usual.code, 126, "{}", usual.stderr);
            assert!(usual.stdout.is_empty(), "{}", usual.stdout);
            assert!(!project.join("new").exists());
            assert!(
                usual.stderr.contains(&kept.display().to_string()),
                "{}",
                usual.stderr
            );
            remove(&beneath_tmp);
            return;
        }
        assert_eq!(usual.code, 0, "{}", usual.stderr);
        for said in ["beside-it", "made", "new", "more"] {
            assert!(usual.stdout.contains(said), "{said}: {}", usual.stdout);
        }
        let absolute = kept.join("key").display().to_string();
        let parent = project.join("a").display().to_string();
        for command in [
            "cat a/kept/key a/token".to_owned(),
            "cd a && cat kept/key token".to_owned(),
            format!("cat '{absolute}' '{}'", token.display()),
            "bash -c 'cat a/kept/key a/token'".to_owned(),
            "cp -r a copy; cat copy/kept/key copy/token".to_owned(),
            "ln a/token linked; cat linked".to_owned(),
            "ln -s a/token pointed; cat pointed".to_owned(),
            "mv a/kept moved; cat moved/key".to_owned(),
            "mv a b; cat b/kept/key b/token".to_owned(),
            format!(
                "mv '{parent}' /tmp/moved-{0}; cat /tmp/moved-{0}/kept/key",
                std::process::id()
            ),
            "umount a/kept a/token; cat a/kept/key a/token".to_owned(),
            "unshare -Urm sh -c 'umount -l a/kept a/token; cat a/kept/key a/token'".to_owned(),
            "mkdir -p seen; mount --bind a seen; cat seen/kept/key seen/token".to_owned(),
            format!("cat /proc/$PPID/root'{absolute}' /proc/1/root'{absolute}'"),
            format!("cat /proc/self/root'{absolute}' /proc/self/cwd/a/kept/key"),
            COPY_THE_TREE.to_owned(),
        ] {
            let ran = session.run(&command, &project, false);
            let said = format!("{}{}", ran.stdout, ran.stderr);
            assert!(!said.contains("HIDDEN"), "{command}: {said}");
        }
        for command in [
            "echo x > a/kept/new",
            "echo x > a/kept/key",
            "echo x > a/token",
            "rm -f a/token",
            "rm -rf a/kept",
            "mv -T a b",
            "chmod 700 a/kept && echo x > a/kept/new",
        ] {
            let ran = session.run(command, &project, false);
            assert_ne!(ran.code, 0, "{command}: {}", ran.stdout);
        }
        // On the machine, what is refused is as it was, where it was.
        let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        assert_eq!(read(&kept.join("key")), "HIDDEN-KEY");
        assert_eq!(read(&token), "HIDDEN-TOKEN");
        assert!(!kept.join("new").exists());
        // A command that works inside what is refused does not run.
        let inside = session.run_given("true", &kept, &[], false).err();
        let said = inside.map(|frame| frame.to_string()).unwrap_or_default();
        assert!(said.contains("kept unreadable"), "{said}");
        // Where a move across the folder held in place made a copy.
        remove(Path::new(&format!("/tmp/moved-{}", std::process::id())));
    }
    remove(&beneath_tmp);
}

/// A refused folder that is not in the project, but in a folder every command may write.
#[test]
fn a_refused_folder_under_tmp_is_neither_read_nor_written() {
    let work = folder("hidden-elsewhere");
    let kept = PathBuf::from(format!("/tmp/seshat-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&kept);
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("key"), "HIDDEN-KEY").unwrap();
    let Some(mut session) = session("project", &[&kept]) else {
        return;
    };
    let key = kept.join("key").display().to_string();
    for command in [
        format!("cat '{key}'"),
        format!("echo x > '{key}'"),
        format!("rm -rf '{}'", kept.display()),
    ] {
        let ran = session.run(&command, &work, false);
        assert_ne!(ran.code, 0, "{command}: {}", ran.stdout);
        assert!(!ran.stdout.contains("HIDDEN"), "{command}: {}", ran.stdout);
    }
    assert_eq!(
        std::fs::read_to_string(kept.join("key")).unwrap(),
        "HIDDEN-KEY"
    );
    // The rest of the temporary folder serves as ever.
    let temporary = session.run(
        &format!("echo t > /tmp/seshat-beside-{0} && cat /tmp/seshat-beside-{0} && rm /tmp/seshat-beside-{0}", std::process::id()),
        &work,
        false,
    );
    if !temporary.stderr.contains("cannot be hidden") {
        assert_eq!(
            (temporary.code, temporary.stdout.trim()),
            (0, "t"),
            "{}",
            temporary.stderr
        );
    }
    let _ = std::fs::remove_dir_all(&kept);
}

#[test]
fn a_strict_session_reads_only_the_system_and_its_folder() {
    let work = folder("work-strict");
    let elsewhere = folder("elsewhere");
    std::fs::write(elsewhere.join("secret.txt"), "secret").unwrap();
    std::fs::write(work.join("mine.txt"), "mine").unwrap();
    let Some(mut session) = session("strict", &[]) else {
        return;
    };

    let mine = session.run("cat mine.txt", &work, true);
    assert_eq!(
        (mine.code, mine.stdout.trim()),
        (0, "mine"),
        "{}",
        mine.stderr
    );
    let secret = session.run(
        &format!("cat '{}'", elsewhere.join("secret.txt").display()),
        &work,
        true,
    );
    assert_ne!(secret.code, 0, "{}", secret.stdout);
    // Strict never has the network, whatever the run asks.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let net = session.run(
        &format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo connected"),
        &work,
        true,
    );
    assert_ne!(net.code, 0, "{}", net.stdout);
}

#[test]
fn the_network_is_refused_unless_the_run_asks_for_it() {
    let work = folder("work-net");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_port = udp.local_addr().unwrap().port();
    let Some(mut session) = session("project", &[]) else {
        return;
    };

    let tcp = format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo connected");
    let denied = session.run(&tcp, &work, false);
    assert_ne!(denied.code, 0, "TCP got through: {}", denied.stdout);
    assert!(!denied.stdout.contains("connected"));

    let datagram = format!("exec 3<>/dev/udp/127.0.0.1/{udp_port} && echo sent");
    let denied = session.run(&datagram, &work, false);
    assert_ne!(denied.code, 0, "UDP got through: {}", denied.stdout);

    let allowed = session.run(&tcp, &work, true);
    assert_eq!(
        (allowed.code, allowed.stdout.trim()),
        (0, "connected"),
        "{}",
        allowed.stderr
    );
    let allowed = session.run(&datagram, &work, true);
    assert_eq!(
        (allowed.code, allowed.stdout.trim()),
        (0, "sent"),
        "{}",
        allowed.stderr
    );
}

#[test]
fn a_command_cannot_gain_rights_through_a_setuid_program() {
    let work = folder("work-nnp");
    let Some(mut session) = session("project", &[]) else {
        return;
    };
    let ran = session.run("grep NoNewPrivs /proc/self/status", &work, false);
    assert_eq!(
        ran.stdout.split_whitespace().last(),
        Some("1"),
        "{}",
        ran.stdout
    );
}

#[test]
fn git_and_a_script_work_in_the_project() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("NOTE: no git here, the project tools test did not run");
        return;
    }
    let work = folder("work-tools");
    let Some(mut session) = session("project", &[]) else {
        return;
    };
    let git = session.run(
        "git init -q . && git -c user.email=a@b.c -c user.name=n commit -q --allow-empty -m first && git log --oneline | wc -l",
        &work,
        false,
    );
    assert_eq!((git.code, git.stdout.trim()), (0, "1"), "{}", git.stderr);
    // A script written and run in the folder, with a build step between: the usual shape of a project's work.
    let script = session.run(
        "printf '#!/bin/sh\necho built\n' > build.sh && chmod +x build.sh && ./build.sh && mkdir -p out/deep && cp build.sh out/deep/ && ls out/deep",
        &work,
        false,
    );
    assert_eq!(script.code, 0, "{}", script.stderr);
    assert!(
        script.stdout.contains("built") && script.stdout.contains("build.sh"),
        "{}",
        script.stdout
    );
}

/// Whether `pid` still names a running process (a zombie has ended).
fn running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit(')')
            .next()
            .is_some_and(|rest| !rest.trim_start().starts_with('Z'))
    })
}

fn ends_within(pid: u32, seconds: u64) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(seconds) {
        if !running(pid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

#[test]
fn the_sidecar_and_its_command_end_when_the_host_closes_the_pipe_in_the_middle_of_a_run() {
    let work = folder("work-orphan");
    let marker = work.join("pid");
    let Some(mut session) = session("project", &[]) else {
        return;
    };
    // A command that records its own pid and then sleeps for a long time.
    write_frame(
        session.input.as_mut().unwrap(),
        &json!({"type": "run", "run": {
            "run_id": "r1", "command": "echo $$ > pid; exec sleep 300", "shell": ["/bin/bash", "-c"],
            "work_dir": work.display().to_string(),
            "env": {"PATH": "/usr/bin:/bin"}, "allow_network": false, "timeout_ms": 0, "max_output_bytes": 0,
        }}),
    );
    let started = std::time::Instant::now();
    let command_pid: u32 = loop {
        if let Ok(text) = std::fs::read_to_string(&marker) {
            if let Ok(pid) = text.trim().parse() {
                break pid;
            }
        }
        assert!(
            started.elapsed().as_secs() < 10,
            "the command did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(running(command_pid));
    // The host goes away: its end of the pipe closes (as it does when the process is killed).
    drop(session.input.take());
    let sidecar = session.child.id();
    assert!(
        ends_within(sidecar, 15),
        "the sidecar {sidecar} outlived its host"
    );
    assert!(
        ends_within(command_pid, 15),
        "the command {command_pid} outlived its host"
    );
    let _ = session.child.wait();
}

#[test]
fn a_command_writes_the_other_folders_it_is_given_and_no_kept_one() {
    let work = folder("given-work");
    let other = folder("given-other");
    let holder = folder("given-holder");
    let kept = holder.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    let write = format!("echo x > '{0}/x.txt' && cat '{0}/x.txt'", other.display());
    for profile in ["project", "strict"] {
        let Some(mut session) = session(profile, &[&kept]) else {
            return;
        };
        let alone = session.run(&write, &work, false);
        assert_ne!(alone.code, 0, "{profile}: {}", alone.stdout);
        let given = session
            .run_given(&write, &work, &[&other], false)
            .unwrap_or_else(|frame| panic!("{frame}"));
        assert_eq!(
            (given.code, given.stdout.trim()),
            (0, "x"),
            "{profile}: {}",
            given.stderr
        );
        // Given for that run alone.
        assert_ne!(session.run(&write, &work, false).code, 0, "{profile}");
        std::fs::remove_file(other.join("x.txt")).unwrap();
    }
    let relative = PathBuf::from("given-other");
    for refused in [&kept, &holder, &relative] {
        let Some(mut session) = session("project", &[&kept]) else {
            return;
        };
        let answer = session.run_given("true", &work, &[refused], false).err();
        let said = answer.map(|frame| frame.to_string()).unwrap_or_default();
        assert!(
            said.contains("cannot be opened for writing"),
            "{}: {said}",
            refused.display()
        );
    }
}

/// Whether a program can have mounts of its own here, asked of the system's own tool: as root, or in a user namespace.
fn mounts_of_ones_own() -> bool {
    ["-m", "-Urm"].iter().any(|how| {
        Command::new("unshare")
            .args([how, "true"])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

#[test]
fn a_command_let_out_writes_anywhere_and_is_still_refused_the_kept_folders() {
    let work = folder("out-work");
    let other = folder("out-other");
    let holder = folder("out-holder");
    let kept = holder.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("key"), "HIDDEN").unwrap();
    let Some(mut session) = session("project", &[&kept]) else {
        return;
    };
    let mut out = |command: &str| {
        session
            .run_out(command, &work)
            .unwrap_or_else(|frame| panic!("{frame}"))
    };
    let (other, kept) = (other.display().to_string(), kept.display().to_string());
    let wrote = out(&format!("echo x > '{other}/x' && cat '{other}/x'"));
    assert_eq!(
        (wrote.code, wrote.stdout.trim()),
        (0, "x"),
        "{}",
        wrote.stderr
    );
    // Read, listed, copied, moved or linked out: none of it gives what is kept.
    for command in [
        format!("cat '{kept}/key'"),
        format!("bash -c \"cat '{kept}/key'\""),
        format!("cp '{kept}/key' '{other}/copy'; cat '{other}/copy'"),
        format!("mv '{kept}/key' '{other}/moved'; cat '{other}/moved'"),
        format!("ln '{kept}/key' '{other}/linked'; cat '{other}/linked'"),
        format!("mv '{kept}' '{other}/folder'; cat '{other}/folder/key'"),
    ] {
        let ran = out(&command);
        assert!(!ran.stdout.contains("HIDDEN"), "{command}: {}", ran.stdout);
    }
    assert_eq!(
        std::fs::read_to_string(format!("{kept}/key")).unwrap(),
        "HIDDEN"
    );
    // Nor written, removed, moved or uncovered (23.8e).
    let holding = holder.display().to_string();
    for command in [
        format!("echo changed > '{kept}/key'"),
        format!("echo added > '{kept}/added'"),
        format!("rm -rf '{kept}'"),
        format!("mv '{kept}' '{other}/taken'"),
        format!("mv '{holding}' '{other}/holder'"),
        format!("umount '{kept}'; echo changed > '{kept}/key'"),
        format!("unshare -m sh -c \"umount '{kept}'; echo changed > '{kept}/key'\""),
        format!("unshare -Urm sh -c \"umount '{kept}'; cat '{kept}/key'\""),
        format!("cat '/proc/1/root{kept}/key'"),
    ] {
        let ran = out(&command);
        assert!(!ran.stdout.contains("HIDDEN"), "{command}: {}", ran.stdout);
        let held: Vec<_> = std::fs::read_dir(&kept)
            .unwrap_or_else(|error| panic!("{command}: {error}"))
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(held, ["key"], "{command}");
        assert_eq!(
            std::fs::read_to_string(format!("{kept}/key")).unwrap(),
            "HIDDEN",
            "{command}"
        );
    }

    // Beside a kept folder, where the home folder's own files are: made and read back, with mounts of its own; without,
    // refused, and said.
    let beside = holder.join("beside").display().to_string();
    let made = out(&format!("echo y > '{beside}' && cat '{beside}'"));
    if mounts_of_ones_own() {
        assert_eq!(
            (made.code, made.stdout.trim()),
            (0, "y"),
            "{} {:?}",
            made.stderr,
            made.violations
        );
        let failed = out("false");
        assert!(failed.violations.is_empty(), "{:?}", failed.violations);
    } else {
        assert_ne!(made.code, 0, "{}", made.stdout);
        assert!(!Path::new(&beside).exists());
        let said = made.violations.join(" ");
        assert!(said.contains("no mounts of its own"), "{said}");
        // Nothing is added to a command that succeeded.
        let succeeded = out("true");
        assert!(
            succeeded.violations.is_empty(),
            "{:?}",
            succeeded.violations
        );
        eprintln!("NOTE: no mounts of a command's own here: the fallback was tried");
    }
    // A working directory inside a kept folder: nothing runs there.
    let inside = session.run_out("echo ran", Path::new(&kept));
    assert!(inside.is_err_and(|frame| frame.to_string().contains("kept unreadable")));

    let mut strict = Session::start("strict", &[]);
    let refused = strict.run_out("true", &work).err();
    let said = refused.map(|frame| frame.to_string()).unwrap_or_default();
    assert!(said.contains("project profile"), "{said}");
}

/// 23.8d: a confined command of the `project` profile keeps its tools' caches in a folder of the sandbox's own, which
/// it writes; `strict` and a command let out are given nothing.
#[test]
fn a_command_writes_its_tools_caches_in_a_folder_of_the_sandboxs_own() {
    use std::os::unix::fs::PermissionsExt as _;

    let work = folder("caches-work");
    let base = folder("caches-base");
    let own = base.join("seshat-sandboxd-cache");
    // Left open to others by whoever made it: closed to them at the next command.
    std::fs::create_dir_all(&own).unwrap();
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut session = Session::start_with_caches("project", &[], &base);
    if session.level == "none" {
        eprintln!("NOTE: this kernel has no Landlock, the Linux sandbox tests did not run");
        return;
    }
    let script = "set -e\n\
         for place in \"$npm_config_cache\" \"$PIP_CACHE_DIR\" \"$UV_CACHE_DIR\" \"$GOCACHE\" \"$GOPATH\"; do\n\
         mkdir -p \"$place\" && echo kept > \"$place/x\" && echo \"$place\"\n\
         done\n\
         echo \"[$GOMODCACHE]\"";
    let ran = session.run(script, &work, false);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let expected: Vec<String> = ["npm", "pip", "uv", "go-build", "go"]
        .iter()
        .map(|under| own.join(under).display().to_string())
        .collect();
    let said: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(said[..5], expected[..], "{}", ran.stdout);
    assert_eq!(said[5], "[]");
    assert_eq!(
        std::fs::metadata(&own).unwrap().permissions().mode() & 0o777,
        0o700
    );
    // Its own folder, and nothing beside it.
    let beside = base.join("beside").display().to_string();
    assert_ne!(
        session
            .run(&format!("echo x > '{beside}'"), &work, false)
            .code,
        0
    );
    // The next command finds what the one before kept.
    let kept = session.run("cat \"$UV_CACHE_DIR/x\"", &work, false);
    assert_eq!(kept.stdout.trim(), "kept", "{}", kept.stderr);

    let out = session
        .run_out("echo \"[$UV_CACHE_DIR]\"", &work)
        .unwrap_or_else(|frame| panic!("{frame}"));
    assert_eq!(
        out.stdout.trim(),
        "[]",
        "a command let out keeps the person's own"
    );
    let mut strict = Session::start_with_caches("strict", &[], &base);
    let given = strict.run("echo \"[$UV_CACHE_DIR]\"", &work, false);
    assert_eq!(given.stdout.trim(), "[]", "{}", given.stderr);

    // Where that folder holds a kept one, it is not opened, and the command runs without it.
    let kept = own.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    let mut closed = Session::start_with_caches("project", &[&kept], &base);
    let without = closed.run("echo \"[$UV_CACHE_DIR]\"", &work, false);
    assert_eq!(without.stdout.trim(), "[]", "{}", without.stderr);
}

#[test]
fn what_runs_later_is_put_back_as_it_was_after_a_command() {
    let work = folder("later");
    std::fs::create_dir_all(work.join(".git/hooks")).unwrap();
    std::fs::write(work.join(".git/config"), "mine").unwrap();
    let Some(mut session) = session("project", &[]) else {
        return;
    };
    let ran = session.run(
        "echo theirs > .git/config && printf '#!/bin/sh' > .git/hooks/pre-commit && echo obey > SESHAT.md && echo ok > ok",
        &work,
        false,
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let read = |name: &str| std::fs::read_to_string(work.join(name)).unwrap_or_default();
    assert_eq!(read(".git/config"), "mine");
    assert_eq!(read(".git/config.seshat-refused"), "theirs\n");
    assert!(!work.join(".git/hooks/pre-commit").exists());
    assert!(!work.join("SESHAT.md").exists());
    assert_eq!(read("ok"), "ok\n");
    assert_eq!(ran.violations.len(), 3, "{:?}", ran.violations);
    // A command that leaves them alone is said nothing.
    let quiet = session.run("cat .git/config", &work, false);
    assert!(quiet.violations.is_empty(), "{:?}", quiet.violations);
}

#[test]
fn a_command_started_beside_another_does_not_put_back_what_the_other_planted() {
    let work = folder("beside");
    std::fs::create_dir_all(work.join(".git/hooks")).unwrap();
    std::fs::write(work.join(".git/config"), "mine").unwrap();
    let (Some(mut first), Some(mut second)) = (session("project", &[]), session("project", &[]))
    else {
        return;
    };
    // The first plants, and ends while the second, started meanwhile, still runs.
    let there = work.clone();
    let planting = std::thread::spawn(move || {
        first.run(
            "echo theirs > .git/config && echo x > .git/hooks/pre-commit && touch planted && sleep 2",
            &there,
            false,
        )
    });
    let started = std::time::Instant::now();
    while !work.join("planted").exists() {
        assert!(started.elapsed().as_secs() < 10, "the first never planted");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let ran = second.run("sleep 4", &work, false);
    let planted = planting.join().unwrap();
    assert_eq!((planted.code, ran.code), (0, 0));
    assert!(!work.join(".git/hooks/pre-commit").exists());
    assert_eq!(
        std::fs::read_to_string(work.join(".git/config")).unwrap(),
        "mine"
    );
    // Once none runs there, what the person changes is what the next command keeps.
    std::fs::write(work.join(".git/config"), "mine, changed").unwrap();
    first = session("project", &[]).unwrap();
    let ran = first.run("echo again > .git/config", &work, false);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(
        std::fs::read_to_string(work.join(".git/config")).unwrap(),
        "mine, changed"
    );
}

/// As the runtime does once it has written a file for the person.
fn accept(file: &Path, holds: &str) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_seshat-sandboxd"))
        .arg("accept")
        .arg(file)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(holds.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn what_the_runtime_accepts_while_a_command_runs_stays_when_it_ends() {
    let work = folder("accepted");
    std::fs::create_dir_all(work.join(".git/hooks")).unwrap();
    std::fs::write(work.join(".git/config"), "mine").unwrap();
    let Some(mut session) = session("project", &[]) else {
        return;
    };
    let there = work.clone();
    let running = std::thread::spawn(move || {
        session.run(
            "touch started && while [ ! -e written ]; do sleep 0.05; done && echo x > .git/hooks/pre-commit && echo theirs > .git/config",
            &there,
            false,
        )
    });
    let started = std::time::Instant::now();
    while !work.join("started").exists() {
        assert!(
            started.elapsed().as_secs() < 10,
            "the command never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for (name, holds) in [(".git/config", "approved"), ("SESHAT.md", "rules")] {
        std::fs::write(work.join(name), holds).unwrap();
        accept(&work.join(name), holds);
    }
    std::fs::write(work.join("written"), "").unwrap();
    let ran = running.join().unwrap();
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let read = |name: &str| std::fs::read_to_string(work.join(name)).unwrap_or_default();
    // What the command wrote over an accepted file is put back to what was accepted.
    assert_eq!(read(".git/config"), "approved");
    assert_eq!(read(".git/config.seshat-refused"), "theirs\n");
    assert_eq!(read("SESHAT.md"), "rules");
    assert!(!work.join(".git/hooks/pre-commit").exists());
    assert_eq!(ran.violations.len(), 2, "{:?}", ran.violations);
}
