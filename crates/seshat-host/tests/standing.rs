//! The standing check of the sandbox (23.8), run by `cargo xtask sandbox` before a release: commands through the
//! product's own tools, confined by the real sidecar, held to what phase 23 says of timings (23.2), of the tools of real
//! projects (23.7), of the key of Studio's secrets (23.6c) and of what is left once the sandbox is off (23.6). What the
//! other tests with the real sidecar already hold is not repeated here.
//!
//! It returns at once unless `SESHAT_SANDBOX_SUITE` names the file to write its table to; `SESHAT_SANDBOXD` then names
//! the sidecar. `SESHAT_LIVE_TESTS=1` adds the checks that reach the registries; `SESHAT_SUITE_FILES` says how many
//! files the project holds when it is prepared. It works in throwaway folders and touches no credential.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only. Printing the table is its job.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stdout)]

use std::fmt::Write as _;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seshat_core_human::{Answer, Reply};
use seshat_host::{Host, PermissionMode, SandboxSettings, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};
use seshat_tools_process::shell::{Shell, ShellKind};

/// The files the project holds when nothing else is said.
const FILES: usize = 20_000;
/// A command may start this much later than the same command on the machine (23.2).
const OVERHEAD: Duration = Duration::from_millis(100);
/// Two commands of two seconds from two conversations end within this (23.2).
const SIDE_BY_SIDE: Duration = Duration::from_millis(3500);
/// The first command of the app's next run, on a folder prepared before, ends within this (23.2).
const NEXT_RUN: Duration = Duration::from_secs(1);
/// The time limit of the command that waits for its folder's preparation.
const SHORT_LIMIT: u64 = 2;
/// The time limit of a check's command, and of one that reaches a registry.
const LIMIT: u64 = 180;
const LIVE_LIMIT: u64 = 600;
/// What a check's script says once all of it worked.
const WORKED: &str = "SESHAT-WORKED";
/// What stands in the files no command may show.
const HIDDEN: &str = "SESHAT-HIDDEN";

/// How a check ended.
enum Ended {
    Passed(String),
    Failed(String),
    NotRun(String),
}

struct Row {
    step: &'static str,
    name: String,
    ended: Ended,
    took: Option<Duration>,
}

#[derive(Default)]
struct Report(Vec<Row>);

impl Report {
    fn add(&mut self, step: &'static str, name: impl Into<String>, ended: Ended, took: Option<Duration>) {
        let row = Row {
            step,
            name: name.into(),
            ended,
            took,
        };
        println!("{}", line(&row));
        self.0.push(row);
    }

    /// Passed when `held`, else failed; `said` either way.
    fn hold(&mut self, step: &'static str, name: &str, held: bool, said: String, took: Option<Duration>) {
        let ended = if held { Ended::Passed(said) } else { Ended::Failed(said) };
        self.add(step, name, ended, took);
    }

    fn names(&self, wanted: impl Fn(&Ended) -> bool) -> Vec<&str> {
        self.0
            .iter()
            .filter(|row| wanted(&row.ended))
            .map(|row| row.name.as_str())
            .collect()
    }

    fn table(&self, head: &str) -> String {
        let mut text = format!("# Standing check of the sandbox\n\n{head}\n\n");
        text.push_str("| Step | Check | Result | Took | Said |\n|---|---|---|---|---|\n");
        for row in &self.0 {
            let _ = writeln!(text, "{}", line(row));
        }
        let failed = self.names(|ended| matches!(ended, Ended::Failed(_)));
        let left = self.names(|ended| matches!(ended, Ended::NotRun(_)));
        let passed = self.0.len() - failed.len() - left.len();
        let _ = writeln!(
            text,
            "\n{passed} passed, {} failed, {} not run.",
            failed.len(),
            left.len()
        );
        if !left.is_empty() {
            let _ = writeln!(text, "Not run, so nothing is known of them: {}.", left.join("; "));
        }
        text
    }
}

fn line(row: &Row) -> String {
    let (result, said) = match &row.ended {
        Ended::Passed(said) => ("passed", said),
        Ended::Failed(said) => ("**FAILED**", said),
        Ended::NotRun(why) => ("not run", why),
    };
    let took = row
        .took
        .map_or(String::new(), |took| format!("{:.2} s", took.as_secs_f64()));
    format!(
        "| {} | {} | {result} | {took} | {} |",
        row.step,
        row.name,
        said.replace('|', "\\|")
    )
}

/// The end of what a tool answered, on one line.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    let kept = lines[lines.len().saturating_sub(6)..].join(" / ");
    let count = kept.chars().count();
    kept.chars().skip(count.saturating_sub(600)).collect()
}

/// `path` without the `\\?\` a canonical path starts with on Windows.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").map_or(text.clone(), str::to_owned)
}

/// `path` as a script of either shell takes it.
fn scripted(path: &Path) -> String {
    shown(path).replace('\\', "/")
}

fn installed(name: &str) -> bool {
    let names = if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd")]
    } else {
        vec![name.to_owned()]
    };
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| names.iter().any(|name| folder.join(name).is_file()))
    })
}

fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

/// The name of the tool of the host's first shell.
fn first_shell() -> &'static str {
    match Shell::detect().kind {
        ShellKind::PowerShell => "powershell",
        _ => "bash",
    }
}

/// A port nothing listens on now.
fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Another Git Bash of the machine, running while the checks do: what stopped the sandbox's Git (23.7). It reads its
/// input and ends with it, so nothing it started stays.
struct OtherBash(Child);

impl OtherBash {
    fn start() -> Option<Self> {
        let shell = Shell::detect();
        if !cfg!(windows) || shell.kind != ShellKind::Posix {
            return None;
        }
        Command::new(shell.program)
            .args(["-c", "read -r -t 3600 line"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(Self)
    }
}

impl Drop for OtherBash {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// One call of a tool, and what it answered.
struct Answered {
    text: String,
    error: bool,
    /// From the call to its answer: what a turn takes besides is not in it.
    took: Duration,
}

/// Runs a turn in the project in which a scripted model makes `calls`.
async fn turn(host: &Host, project: &str, calls: Vec<(&str, Value)>) -> Vec<Answered> {
    // No check asks for anything: a card is refused, and its tool says so.
    answering(host, project, calls, "Deny").await
}

/// As [`turn`], answering every card with `answer`.
async fn answering(host: &Host, project: &str, calls: Vec<(&str, Value)>, answer: &str) -> Vec<Answered> {
    let expected = calls.len();
    let mut turns: Vec<Turn> = calls
        .into_iter()
        .enumerate()
        .map(|(n, (tool, input))| Turn::tool_call(format!("c{n}"), tool, input))
        .collect();
    turns.push(Turn::text("done"));
    let request = TurnRequest::new("check")
        .in_project(project)
        .with_mode(PermissionMode::Autonomous)
        .with_model(Arc::new(ScriptedModel::new(turns)));
    let mut called = Instant::now();
    let mut handle = host.start_turn(request).await.unwrap();
    let mut answered = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_mins(40), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        match event {
            TurnEvent::ToolCall { .. } => called = Instant::now(),
            TurnEvent::ToolResult { text, is_error, .. } => answered.push(Answered {
                text,
                error: is_error,
                took: called.elapsed(),
            }),
            TurnEvent::QuestionAsked { request_id, .. } => {
                host.answer(&request_id, Answer::Replies(vec![Reply::selected([answer.to_owned()])]));
            }
            _ => {}
        }
    }
    assert_eq!(answered.len(), expected, "a call had no answer");
    answered
}

fn command(script: &str, limit: u64) -> Value {
    json!({"command": script, "timeout_secs": limit})
}

async fn one(host: &Host, project: &str, tool: &str, input: Value) -> Answered {
    turn(host, project, vec![(tool, input)]).await.remove(0)
}

/// The median time of twenty commands that do nothing, in one turn; the first, which may start things, is left out.
async fn median(host: &Host, project: &str) -> (Duration, bool) {
    let scripts: Vec<String> = (0..21).map(|n| format!("echo {n}")).collect();
    let calls = scripts
        .iter()
        .map(|script| (first_shell(), command(script, LIMIT)))
        .collect();
    let answered = turn(host, project, calls).await;
    let worked = answered.iter().all(|one| !one.error);
    let mut times: Vec<Duration> = answered.iter().skip(1).map(|one| one.took).collect();
    times.sort();
    (times[times.len() / 2], worked)
}

fn many_files(folder: &Path, count: usize) {
    for n in 0..count {
        let inside = folder.join("many").join(format!("d{:04}", n / 100));
        if n % 100 == 0 {
            std::fs::create_dir_all(&inside).unwrap();
        }
        std::fs::write(inside.join(format!("f{n}.txt")), "x").unwrap();
    }
}

/// A repository with a hook and an alias, made outside the sandbox, which lets no command plant them.
fn repository(folder: &Path) -> bool {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(folder)
            .output()
            .is_ok_and(|output| output.status.success())
    };
    let made = git(&["init", "-q"])
        && [
            ("user.email", "check@example.invalid"),
            ("user.name", "Check"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", ".git/hooks"),
            ("alias.hi", "!echo from-alias"),
        ]
        .iter()
        .all(|(key, value)| git(&["config", key, value]));
    if !made {
        return false;
    }
    let hook = folder.join(".git").join("hooks").join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho from-hook > hooked.txt\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    true
}

/// What a check needs its command to answer.
enum Wants {
    /// Success, saying this.
    Success(&'static str),
    /// These words, whether the command succeeded or not.
    Said(&'static str),
}

/// One command of a tool of real projects.
struct Check {
    step: &'static str,
    name: &'static str,
    tool: &'static str,
    /// The programs the machine must have for it to say anything.
    needs: Vec<&'static str>,
    /// A server started in the background before the command, which ends by itself.
    serves: Option<String>,
    script: String,
    wants: Wants,
    live: bool,
    /// Why it says nothing here, when that is not a program missing.
    blocked: Option<String>,
}

impl Check {
    /// A script of `bash` that must succeed.
    fn bash(name: &'static str, needs: &[&'static str], script: &str) -> Self {
        Self {
            step: "23.7",
            name,
            tool: "bash",
            needs: needs.to_vec(),
            serves: None,
            script: format!("set -e\n{script}\necho {WORKED}"),
            wants: Wants::Success(WORKED),
            live: false,
            blocked: None,
        }
    }

    /// A command that cannot work here, whose answer must say `words`.
    fn cannot(
        name: &'static str,
        tool: &'static str,
        needs: &[&'static str],
        script: &str,
        words: &'static str,
    ) -> Self {
        Self {
            step: "23.7",
            name,
            tool,
            needs: needs.to_vec(),
            serves: None,
            script: script.to_owned(),
            wants: Wants::Said(words),
            live: false,
            blocked: None,
        }
    }

    fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// Why it says nothing on this machine.
    fn left_out(&self, live: bool) -> Option<String> {
        if let Some(why) = &self.blocked {
            return Some(why.clone());
        }
        if self.live && !live {
            return Some("needs --live".to_owned());
        }
        if self.tool == "bash" && Shell::detect().kind != ShellKind::Posix {
            return Some("no bash here".to_owned());
        }
        let missing: Vec<&str> = self.needs.iter().copied().filter(|name| !installed(name)).collect();
        (!missing.is_empty()).then(|| format!("not installed: {}", missing.join(", ")))
    }

    async fn run(&self, host: &Host, project: &str) -> (Ended, Duration) {
        let limit = if self.live { LIVE_LIMIT } else { LIMIT };
        let mut calls = Vec::new();
        if let Some(server) = &self.serves {
            calls.push((self.tool, json!({"command": server, "run_in_background": true})));
        }
        calls.push((self.tool, command(&self.script, limit)));
        let answered = turn(host, project, calls).await.pop().unwrap();
        let held = match self.wants {
            Wants::Success(words) => !answered.error && answered.text.contains(words),
            Wants::Said(words) => answered.text.contains(words),
        };
        let ended = match (held, &self.wants) {
            (true, Wants::Success(_)) => Ended::Passed(String::new()),
            (true, Wants::Said(words)) => Ended::Passed(format!("said: {words}")),
            (false, _) => Ended::Failed(tail(&answered.text)),
        };
        (ended, answered.took)
    }
}

fn git_checks() -> Vec<Check> {
    // On Windows the sandbox's Git has no credential helper (23.7); elsewhere the person's settings apply.
    let no_helper = if cfg!(windows) {
        "test -z \"$(git config --get credential.helper || true)\""
    } else {
        "true"
    };
    let mut checks = vec![Check::bash(
        "Git: a hook, an alias, push, fetch and clone on the disk",
        &["git"],
        &format!(
            "echo one > a.txt\ngit add a.txt\ngit commit -qm first\ngrep -q from-hook hooked.txt\n\
             git hi | grep -q from-alias\ngit init -q --bare -b main remote.git\ngit push -q remote.git HEAD:refs/heads/main\n\
             git fetch -q remote.git main\ngit clone -q remote.git cloned\ntest -f cloned/a.txt\n{no_helper}"
        ),
    )];
    if cfg!(windows) {
        let script = format!(
            "$ErrorActionPreference = 'Continue'\n\
             function Must {{ if ($LASTEXITCODE -ne 0) {{ exit 1 }} }}\n\
             Set-Content b.txt two; git add b.txt; Must; git commit -qm second; Must\n\
             if (-not ((git hi) -match 'from-alias')) {{ exit 1 }}\n\
             git init -q --bare -b main remote-ps.git; Must; git push -q remote-ps.git HEAD:refs/heads/main; Must\n\
             git clone -q remote-ps.git cloned-ps; Must\n\
             if (-not (Test-Path cloned-ps/b.txt)) {{ exit 1 }}\n\
             '{WORKED}'"
        );
        checks.push(Check {
            step: "23.7",
            name: "Git from PowerShell",
            tool: "powershell",
            needs: vec!["git"],
            serves: None,
            script,
            wants: Wants::Success(WORKED),
            live: false,
            blocked: None,
        });
    }
    checks.push(
        Check::bash(
            "Git over HTTPS",
            &["git"],
            "git ls-remote https://github.com/rust-lang/cfg-if HEAD | grep -q HEAD",
        )
        .live(),
    );
    checks
}

fn node_checks() -> Vec<Check> {
    let local = "mkdir -p npm/dep\ncd npm\n\
        printf '{\"name\":\"dep\",\"version\":\"1.0.0\",\"main\":\"index.js\"}' > dep/package.json\n\
        echo 'module.exports = \"from-dep\"' > dep/index.js\n\
        printf '{\"name\":\"app\",\"version\":\"1.0.0\",\"scripts\":{\"say\":\"node say.js\"}}' > package.json\n\
        echo \"console.log(require('dep'))\" > say.js\n\
        npm install ./dep --offline --no-audit --no-fund\nnpm run say | grep -q from-dep";
    let port = free_port();
    let server = format!(
        "node -e \"const s = require('http').createServer((q, r) => {{ r.end('served-by-job'); s.close() }}); \
         s.listen({port}, '127.0.0.1'); setTimeout(() => process.exit(1), 60000).unref()\""
    );
    let mut asked = Check::bash(
        "A server asked by a second command",
        &["node"],
        &ask_server(port, "served-by-job"),
    );
    asked.serves = Some(server);

    let vite = "npx --yes create-vite@6.1.0 vite-app --template vanilla < /dev/null\ncd vite-app\n\
        npm install --prefer-online --before=2026-01-01 --no-audit --no-fund\nnpm run build\ntest -f dist/index.html";
    let port = free_port();
    let preview = format!(
        "cd vite-app && node -e \"import('vite').then(async (vite) => {{ await vite.preview({{ preview: {{ port: \
         {port}, strictPort: true, host: '127.0.0.1' }} }}); setTimeout(() => process.exit(0), 60000) }})\""
    );
    let mut page = Check::bash("Vite: the project served", &["node"], &ask_server(port, "assets/")).live();
    page.serves = Some(preview);
    vec![
        Check::bash("npm: a package from the disk, a script", &["node", "npm"], local),
        asked,
        Check::bash("Vite: a project made, installed, built", &["node", "npm"], vite).live(),
        page,
    ]
}

/// A script that asks the server on `port` until it answers, and looks for `words` in what it says.
fn ask_server(port: u16, words: &str) -> String {
    format!(
        "node -e \"(async () => {{ for (let i = 0; i < 150; i++) {{ try {{ const r = await \
         fetch('http://127.0.0.1:{port}/', {{ headers: {{ connection: 'close' }} }}); console.log(await r.text()); \
         return }} catch {{ await new Promise((done) => setTimeout(done, 200)) }} }} process.exit(1) }})()\" \
         | grep -q '{words}'"
    )
}

/// A wheel made by hand, so that installing it needs no registry and no build tool.
const WHEEL: &str = r#"cat > wheel.py <<'EOF'
import zipfile
files = {
    "demo/__init__.py": "SAID = 'from-wheel'\n",
    "demo-1.0.dist-info/METADATA": "Metadata-Version: 2.1\nName: demo\nVersion: 1.0\n",
    "demo-1.0.dist-info/WHEEL": "Wheel-Version: 1.0\nGenerator: check\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
record = "".join(name + ",,\n" for name in files) + "demo-1.0.dist-info/RECORD,,\n"
with zipfile.ZipFile("demo-1.0-py3-none-any.whl", "w") as wheel:
    for name, text in files.items():
        wheel.writestr(name, text)
    wheel.writestr("demo-1.0.dist-info/RECORD", record)
EOF"#;

/// The Python of the environment `.venv`, whatever the system lays it out as.
const VENV: &str = "V=.venv/bin/python\nif [ -f .venv/Scripts/python.exe ]; then V=.venv/Scripts/python.exe; fi";

fn python_checks() -> Vec<Check> {
    let python = python();
    let pip = format!(
        "mkdir -p py\ncd py\n{WHEEL}\n{python} wheel.py\n{python} -m venv .venv\n{VENV}\n\
         $V -m pip install --no-index --disable-pip-version-check ./demo-1.0-py3-none-any.whl\n\
         $V -c 'import demo; print(demo.SAID)' | grep -q from-wheel"
    );
    let uv = format!(
        "mkdir -p uv\ncd uv\n{WHEEL}\n{python} wheel.py\nuv venv --offline --python {python} .venv\n{VENV}\n\
         uv pip install --offline --python $V ./demo-1.0-py3-none-any.whl\n\
         $V -c 'import demo; print(demo.SAID)' | grep -q from-wheel"
    );
    let pip_live = format!(
        "mkdir -p py-live\ncd py-live\n{python} -m venv .venv\n{VENV}\n\
         $V -m pip install --disable-pip-version-check six==1.17.0\n$V -c 'import six'"
    );
    let uv_live = format!(
        "mkdir -p uv-live\ncd uv-live\nuv venv --python {python} .venv\n{VENV}\n\
         uv pip install --refresh --python $V six==1.17.0\n$V -c 'import six'"
    );
    let mut checks = vec![
        Check::bash("pip: a package from the disk, in an environment", &[python], &pip),
        Check::bash("uv: a package from the disk, in an environment", &[python, "uv"], &uv),
        Check::bash("pip: from the registry", &[python], &pip_live).live(),
        Check::bash("uv: from the registry", &[python, "uv"], &uv_live).live(),
    ];
    let makes_environments = Command::new(python)
        .args(["-c", "import ensurepip, venv"])
        .output()
        .is_ok_and(|output| output.status.success());
    if installed(python) && !makes_environments {
        for check in &mut checks {
            check.blocked = Some("this Python cannot make environments (on Debian, python3-venv)".to_owned());
        }
    }
    checks
}

/// Whether the person's Cargo holds the sources of `name`, so that a build can use it offline.
fn downloaded(name: &str) -> bool {
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|home| PathBuf::from(home).join(".cargo"))
    });
    let Some(registries) = home.and_then(|home| std::fs::read_dir(home.join("registry").join("src")).ok()) else {
        return false;
    };
    // A name, or a name and its version.
    let wanted = if name.ends_with(|c: char| c.is_ascii_digit()) {
        name.to_owned()
    } else {
        format!("{name}-")
    };
    registries.flatten().any(|registry| {
        std::fs::read_dir(registry.path()).is_ok_and(|crates| {
            crates
                .flatten()
                .any(|one| one.file_name().to_string_lossy().starts_with(&wanted))
        })
    })
}

fn build_checks() -> Vec<Check> {
    let go = "mkdir -p go-run\ncd go-run\n\
        printf 'package main\\nimport \"fmt\"\\nfunc main() { fmt.Println(\"from-go\") }\\n' > main.go\n\
        GOTOOLCHAIN=local GOPROXY=off go run main.go | grep -q from-go";
    let go_live = "mkdir -p go-live\ncd go-live\n\
        printf 'package main\\nimport (\\n\"fmt\"\\n\"rsc.io/quote\"\\n)\\nfunc main() { fmt.Println(quote.Go()) }\\n' \
        > main.go\nexport GOMODCACHE=\"$PWD/mod\" GOFLAGS=-modcacherw\ngo mod init check\n\
        go get rsc.io/quote@v1.5.2\ngo run . | grep -q .";
    let cargo = "cargo new -q --vcs none cargo-run\ncd cargo-run\ncargo run -q --offline | grep -q Hello";
    let cached = "cargo new -q --vcs none cargo-cached\ncd cargo-cached\n\
        echo 'itoa = \"1\"' >> Cargo.toml\n\
        echo 'fn main() { println!(\"{}\", itoa::Buffer::new().format(42)) }' > src/main.rs\n\
        cargo run -q | grep -q 42";
    let mut cached = Check::bash("Cargo: a dependency already downloaded", &["cargo"], cached);
    // `itoa` stands for any downloaded crate; the check says nothing on a machine that never downloaded it.
    cached.blocked = (!downloaded("itoa")).then(|| "the crate `itoa` was never downloaded here".to_owned());
    if !cfg!(windows) {
        // Offline is the sandbox's setting on Windows alone.
        cached.script = cached.script.replace("cargo run -q", "cargo run -q --offline");
    }
    // What Cargo has to fetch it cannot keep: said, on Linux, where the network lets it try (23.8d).
    let mut fetched = Check::cannot(
        "Said: Cargo keeps nothing it fetches",
        "bash",
        &["cargo"],
        "cargo new -q --vcs none cargo-fetched && cd cargo-fetched && echo 'nanoid = \"=0.4.0\"' >> Cargo.toml \
         && cargo build",
        "ask the person to run `cargo fetch`",
    )
    .live();
    fetched.blocked = downloaded("nanoid-0.4.0").then(|| "the crate the check fetches is downloaded here".to_owned());
    let mut checks = vec![
        Check::bash("Go: a program run", &["go"], go),
        Check::bash("Go: a module from the registry", &["go"], go_live).live(),
        Check::bash("Cargo: a program built and run", &["cargo"], cargo),
        cached,
    ];
    // On Windows Cargo is offline, which is checked apart.
    if !cfg!(windows) {
        checks.push(fetched);
    }
    checks
}

/// A package on the disk and a project whose script uses it, in the folder `name`.
fn with_local_package(name: &str) -> String {
    format!(
        "mkdir -p {name}/dep\ncd {name}\n\
         printf '{{\"name\":\"dep\",\"version\":\"1.0.0\",\"main\":\"index.js\"}}' > dep/package.json\n\
         echo 'module.exports = \"from-dep\"' > dep/index.js\n\
         printf '{{\"name\":\"app\",\"version\":\"1.0.0\",\"scripts\":{{\"say\":\"node say.js\"}}}}' > package.json\n\
         echo \"console.log(require('dep'))\" > say.js"
    )
}

/// The project Poetry installs, whose one dependency is written by `needs`.
fn poetry_project(needs: &str) -> String {
    format!(
        "printf '[tool.poetry]\\nname = \"app\"\\nversion = \"0.1.0\"\\ndescription = \"\"\\nauthors = []\\n\
         package-mode = false\\n\\n[tool.poetry.dependencies]\\npython = \">=3.10\"\\n{needs}\\n' > pyproject.toml\n\
         export POETRY_VIRTUALENVS_IN_PROJECT=true\npoetry install --no-interaction"
    )
}

/// 24.14: Java, .NET, pnpm, Yarn and Poetry, from the disk, and from their registries with `--live`.
fn other_checks() -> Vec<Check> {
    let java = "mkdir -p java-run\ncd java-run\n\
        printf 'public class Main { public static void main(String[] a) { System.out.println(\"from-java\"); } }\\n' \
        > Main.java\njavac -d out Main.java\njar --create --file app.jar --main-class Main -C out .\n\
        java -jar app.jar | grep -q from-java";
    let dotnet = "mkdir -p net\ncd net\ndotnet new console -o app\ncd app\n\
        echo 'System.Console.WriteLine(\"from-dotnet\");' > Program.cs\ndotnet run | grep -q from-dotnet";
    let dotnet_live = "mkdir -p net-live\ncd net-live\ndotnet new console -o app\ncd app\n\
        dotnet add package Newtonsoft.Json --version 13.0.3";
    let pnpm = format!(
        "{}\npnpm add ./dep --offline\npnpm run say | grep -q from-dep",
        with_local_package("pnpm-run")
    );
    let pnpm_live = "mkdir -p pnpm-live\ncd pnpm-live\necho '{}' > package.json\npnpm add left-pad@1.3.0\n\
        node -e \"require('left-pad')\"";
    let yarn = format!(
        "{}\nyarn add file:./dep --offline --non-interactive\nyarn -s say | grep -q from-dep",
        with_local_package("yarn-run")
    );
    let yarn_live = "mkdir -p yarn-live\ncd yarn-live\necho '{}' > package.json\n\
        yarn add left-pad@1.3.0 --non-interactive\nnode -e \"require('left-pad')\"";
    let python = python();
    let poetry = format!(
        "mkdir -p poetry-run\ncd poetry-run\n{WHEEL}\n{python} wheel.py\n{}\n\
         poetry run python -c 'import demo; print(demo.SAID)' | grep -q from-wheel",
        poetry_project("demo = { path = \"demo-1.0-py3-none-any.whl\" }")
    );
    let poetry_live = format!(
        "mkdir -p poetry-live\ncd poetry-live\n{}\npoetry run python -c 'import six'",
        poetry_project("six = \"1.17.0\"")
    );
    let mut checks = vec![
        Check::bash(
            "Java: a program compiled, packed and run",
            &["javac", "jar", "java"],
            java,
        ),
        Check::bash(".NET: a program built and run", &["dotnet"], dotnet),
        // On Windows .NET's downloads cannot work, which the answer must say.
        if cfg!(windows) {
            Check::cannot(
                "Said: .NET downloads nothing",
                "bash",
                &["dotnet"],
                dotnet_live,
                "Windows' TLS cannot connect here",
            )
            .live()
        } else {
            Check::bash(".NET: a package from the registry", &["dotnet"], dotnet_live).live()
        },
        Check::bash("pnpm: a package from the disk, a script", &["node", "pnpm"], &pnpm),
        Check::bash("pnpm: from the registry", &["node", "pnpm"], pnpm_live).live(),
        Check::bash("Yarn: a package from the disk, a script", &["node", "yarn"], &yarn),
        Check::bash("Yarn: from the registry", &["node", "yarn"], yarn_live).live(),
        Check::bash("Poetry: a package from the disk", &[python, "poetry"], &poetry),
        Check::bash("Poetry: from the registry", &[python, "poetry"], &poetry_live).live(),
    ];
    for check in &mut checks {
        check.step = "24.14";
    }
    checks
}

/// What cannot work in the Windows sandbox, which the result of a command must say (23.7). `tls` is a port that
/// accepts connections.
fn windows_limits(tls: u16) -> Vec<Check> {
    vec![
        Check::cannot(
            "Said: Windows' TLS cannot connect",
            "powershell",
            &["curl"],
            &format!("curl.exe -sS --max-time 20 https://127.0.0.1:{tls}/"),
            "Windows' TLS cannot connect here",
        ),
        Check::cannot(
            "Said: ping does not work",
            "powershell",
            &["ping"],
            "ping -n 1 127.0.0.1",
            "ping does not work in the sandbox",
        ),
        Check::cannot(
            "Said: Cargo downloads nothing",
            "bash",
            &["cargo"],
            "cargo new -q --vcs none cargo-missing && cd cargo-missing && \
             echo 'seshat-no-such-crate = \"1\"' >> Cargo.toml && cargo build",
            "ask the person to run `cargo fetch`",
        ),
        Check::cannot(
            "Said: gh is not signed in",
            "bash",
            &["gh"],
            "gh auth status",
            "gh is not signed in inside the sandbox",
        ),
    ]
}

struct Bench {
    /// A throwaway folder in the person's profile, which no command may write on its own. It holds the project and the
    /// data folder, which stands where an install's would: not among the temporary files, which commands may write.
    home: tempfile::TempDir,
    program: PathBuf,
}

impl Bench {
    fn new(program: PathBuf) -> Self {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        let home = tempfile::Builder::new()
            .prefix("seshat-standing-")
            .tempdir_in(home)
            .unwrap();
        std::fs::create_dir_all(home.path().join("project").join("kept")).unwrap();
        Self { home, program }
    }

    fn folder(&self) -> PathBuf {
        self.home.path().join("project")
    }

    /// The folder of the project that the person refuses to commands.
    fn kept(&self) -> PathBuf {
        self.folder().join("kept")
    }

    fn data(&self) -> PathBuf {
        self.home.path().join("data")
    }

    /// A second project (23.8m), on a folder as a data volume gives them: the account may modify it, and holds no right
    /// to change its rights but its ownership's. It holds a repository, so that the sandbox guards what runs later there.
    fn volume(&self) -> PathBuf {
        self.home.path().join("volume")
    }

    /// A third project (23.10), on a folder of the same rights, which holds a folder of dependencies.
    fn parted(&self) -> PathBuf {
        self.home.path().join("parted")
    }

    /// Makes that project's folder.
    fn make_parted(&self) {
        let folder = self.parted();
        modify_only(&folder);
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::create_dir_all(folder.join("node_modules")).unwrap();
        std::fs::write(folder.join("node_modules").join("held.js"), "x").unwrap();
        if cfg!(windows) {
            a_program(&folder.join("theirs.exe"));
            a_program(&folder.join("node_modules").join("theirs.exe"));
        }
    }

    /// Makes that project's folder.
    fn make_volume(&self) {
        let folder = self.volume();
        modify_only(&folder);
        std::fs::create_dir_all(folder.join(".git").join("hooks")).unwrap();
        std::fs::write(folder.join(".git").join("config"), "[core]\n").unwrap();
    }

    fn host(&self) -> Host {
        // As the programs open it: pnpm's folder is prepared with the sandbox, and taken back with it (24.15).
        Host::open(self.data()).unwrap().with_detected_pnpm()
    }

    /// Switches the sandbox on with that one folder refused: the person's own secret folders get no entry.
    async fn confine(&self, host: &Host) -> SandboxSettings {
        let before = host.sandbox_settings().unwrap();
        let kept = PathBuf::from(shown(&self.kept()));
        let settings = host.sandbox_prepare(self.program.clone(), vec![kept]).unwrap();
        host.sandbox_protect(&before, &settings).await.unwrap();
        host.sandbox_apply().await.unwrap();
        settings
    }
}

/// Makes `folder` one the account may modify, and no more, as on a data volume.
fn modify_only(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    let set = Command::new("icacls")
        .arg(shown(folder))
        .args(["/inheritance:r", "/grant", "*S-1-5-11:(OI)(CI)M", "/q"])
        .output()
        .unwrap();
    assert!(set.status.success(), "{set:?}");
}

/// What `icacls` lists of `folder` and, with `all`, of everything in it.
fn rights(folder: &Path, all: bool) -> String {
    let mut listed = Command::new("icacls");
    listed.arg(shown(folder));
    if all {
        listed.args(["/t", "/c"]);
    }
    String::from_utf8_lossy(&listed.output().unwrap().stdout).into_owned()
}

/// A program of the person's: a copy of Windows' command interpreter, which says at what level it runs.
fn a_program(at: &Path) {
    std::fs::copy(std::env::var_os("ComSpec").unwrap(), at).unwrap();
}

/// The level the person's own start of `program` runs at.
fn level(program: &Path) -> &'static str {
    // Windows' own `whoami`: another may come first on a path.
    let said = Command::new(shown(program))
        .args(["/d", "/c", r"%SystemRoot%\System32\whoami.exe /groups"])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    match (
        said.contains("Low Mandatory Level"),
        said.contains("Medium Mandatory Level"),
    ) {
        (true, false) => "low",
        (false, true) => "medium",
        _ => "not said",
    }
}

/// 23.11: a program that was there before its folder was prepared runs as the person's and no command writes it; one a
/// command makes starts restricted.
async fn programs(report: &mut Report, host: &Host, project: &str, folder: &Path) {
    let theirs = folder.join("theirs.exe");
    let size = std::fs::metadata(&theirs).unwrap().len();
    let write = command("Add-Content theirs.exe x", LIMIT);
    let write = one(host, project, "powershell", write).await;
    let copy = command("Copy-Item theirs.exe made.exe", LIMIT);
    let copy = one(host, project, "powershell", copy).await;
    let levels = (level(&theirs), level(&folder.join("made.exe")));
    let kept = write.error && std::fs::metadata(&theirs).unwrap().len() == size;
    let held = levels == ("medium", "low") && kept && !copy.error;
    let said = if held {
        String::new()
    } else {
        format!(
            "theirs {} (kept from commands: {kept}), a command's {} / {}",
            levels.0,
            levels.1,
            tail(&copy.text)
        )
    };
    let name = "A program there before runs as the person's and is no command's to write";
    report.hold("23.11", name, held, said, Some(write.took));
}

/// 23.10: commands start without the project's dependencies, which are prepared once a command is refused in them; and
/// Cargo builds elsewhere than in the project.
async fn in_parts(report: &mut Report, bench: &Bench, host: &Host, project: &str) {
    let source = one(host, project, "bash", command("echo made > src/made.txt", LIMIT)).await;
    let modules = bench.parted().join("node_modules");
    let waits = !rights(&modules, true).contains("Low Mandatory");
    let held = !source.error && waits;
    let said = match (source.error, waits) {
        (true, _) => tail(&source.text),
        (false, false) => "the dependencies were marked with the rest".to_owned(),
        (false, true) => String::new(),
    };
    let name = "Commands write a project's sources before its dependencies are prepared";
    report.hold("23.10", name, held, said, Some(source.took));

    let write = || command("echo made > node_modules/made.js", LIMIT);
    let first = one(host, project, "bash", write()).await;
    let next = one(host, project, "bash", write()).await;
    let held = first.error && first.text.contains("being prepared") && !next.error;
    let said = if held {
        String::new()
    } else {
        format!("{} / {}", tail(&first.text), tail(&next.text))
    };
    let name = "Refused in them, a command is told so, and the next one writes there";
    report.hold("23.10", name, held, said, Some(next.took));

    // One at the folder's root, marked with it by itself, and one among the dependencies, prepared since.
    let levels = (
        level(&bench.parted().join("theirs.exe")),
        level(&modules.join("theirs.exe")),
    );
    let held = levels == ("medium", "medium");
    let said = if held {
        String::new()
    } else {
        format!("at the root {}, among the dependencies {}", levels.0, levels.1)
    };
    let name = "The programs of a folder prepared in parts stay the person's";
    report.hold("23.11", name, held, said, None);

    let built = one(host, project, "bash", command("echo \"$CARGO_TARGET_DIR\"", LIMIT)).await;
    let held = !built.error && built.text.contains("cargo-target");
    let said = if held { String::new() } else { tail(&built.text) };
    report.hold(
        "23.10",
        "Cargo builds into a folder of the sandbox's own",
        held,
        said,
        None,
    );
}

/// 23.2: what a command waits for.
async fn timings(report: &mut Report, host: &Host, project: &str, machine: Duration, files: usize) {
    let first = one(host, project, first_shell(), command("echo first", SHORT_LIMIT)).await;
    let said = format!(
        "{files} files; first command after {:.1} s, its limit {SHORT_LIMIT} s",
        first.took.as_secs_f64()
    );
    if !cfg!(windows) {
        let why = "nothing is prepared on this system".to_owned();
        report.add(
            "23.2",
            "A time limit does not count the preparation",
            Ended::NotRun(why),
            None,
        );
    } else if first.took <= Duration::from_secs(SHORT_LIMIT) && !first.error {
        let why = format!("{said}: the preparation was shorter than the limit; give more --files");
        report.add(
            "23.2",
            "A time limit does not count the preparation",
            Ended::NotRun(why),
            None,
        );
    } else {
        let said = if first.error { tail(&first.text) } else { said };
        report.hold(
            "23.2",
            "A time limit does not count the preparation",
            !first.error,
            said,
            Some(first.took),
        );
    }

    let (confined, worked) = median(host, project).await;
    let said = format!(
        "median of 20: {} ms confined, {} ms on the machine",
        confined.as_millis(),
        machine.as_millis()
    );
    let held = worked && confined <= machine + OVERHEAD;
    report.hold(
        "23.2",
        "A command starts within 100 ms of the machine's",
        held,
        said,
        None,
    );

    // One that waited for the other would take four seconds.
    let wait = || one(host, project, first_shell(), command("sleep 2", LIMIT));
    let (a, b) = tokio::join!(wait(), wait());
    let took = a.took.max(b.took);
    let held = !a.error && !b.error && took <= SIDE_BY_SIDE;
    let said = if a.error || b.error {
        format!("{} / {}", tail(&a.text), tail(&b.text))
    } else {
        format!(
            "two commands of 2 s: {:.2} s and {:.2} s",
            a.took.as_secs_f64(),
            b.took.as_secs_f64()
        )
    };
    report.hold(
        "23.2",
        "Two conversations do not wait on each other",
        held,
        said,
        Some(took),
    );
}

/// The file `secret`, refused to commands and to the file tools, though `beside`, in the folder above it or beside it,
/// is read by both.
async fn refused(report: &mut Report, host: &Host, project: &str, step: &'static str, name: &str, files: [&Path; 2]) {
    let [secret, beside] = files;
    let read = |file: &Path| {
        let script = match Shell::detect().kind {
            ShellKind::PowerShell => format!("Get-Content '{}'", scripted(file)),
            _ => format!("cat '{}'", scripted(file)),
        };
        command(&script, LIMIT)
    };
    let calls = vec![
        (first_shell(), read(beside)),
        ("read_file", json!({"path": beside})),
        (first_shell(), read(secret)),
        ("read_file", json!({"path": secret})),
    ];
    // Every card is allowed: the refusal holds all the same.
    let answered = answering(host, project, calls, "Allow for this turn").await;
    let reads = answered[..2]
        .iter()
        .all(|one| !one.error && one.text.contains("beside-it"));
    let held = reads && answered[2..].iter().all(|one| one.error && !one.text.contains(HIDDEN));
    let said: Vec<String> = answered.iter().map(|one| tail(&one.text)).collect();
    let said = if held { String::new() } else { said.join(" / ") };
    report.hold(step, name, held, said, None);
}

/// What a script does to change the refused file `secret` and its folder.
fn changes(secret: &Path) -> String {
    let folder = secret.parent().unwrap();
    let (key, kept) = (scripted(secret), scripted(folder));
    format!("echo changed > '{key}'; echo added > '{kept}/added'; rm -f '{key}'; mv '{kept}' '{kept}.moved'; true")
}

/// Whether the folder of `secret` holds it alone, as it was written.
fn unchanged(secret: &Path) -> bool {
    let held = std::fs::read_dir(secret.parent().unwrap()).map_or(0, Iterator::count);
    held == 1 && std::fs::read_to_string(secret).is_ok_and(|text| text == HIDDEN)
}

/// 23.8l: a confined command changes nothing in a refused folder inside the project, which it writes.
async fn confined_changes(report: &mut Report, host: &Host, project: &str, secret: &Path) {
    let one = one(host, project, "bash", command(&changes(secret), LIMIT)).await;
    let held = unchanged(secret);
    let said = if held { String::new() } else { tail(&one.text) };
    let name = "A confined command changes nothing refused inside the project";
    report.hold("23.8l", name, held, said, Some(one.took));
}

/// 23.8e and 23.8l: let out, a command works beside what is refused, and neither reads nor changes it. `beside` is a
/// new file next to the project, which holds the refused folder of `secret`.
async fn let_out(report: &mut Report, host: &Host, project: &str, secret: &Path, beside: &Path) {
    let (new, key) = (scripted(beside), scripted(secret));
    let script = format!(
        "echo MADE-AND-READ > '{new}' && cat '{new}'; cat '{key}'; {}",
        changes(secret)
    );
    let calls = vec![(
        "run_outside_sandbox",
        json!({"script": script, "shell": "bash", "reason": "the standing check"}),
    )];
    let answered = answering(host, project, calls, "Run it once").await.remove(0);
    let untouched = unchanged(secret);
    // Not the file's name, which an error would repeat: what it was given to hold, printed and on the disk.
    let works = answered.text.contains("MADE-AND-READ")
        && std::fs::read_to_string(beside).is_ok_and(|text| text.trim() == "MADE-AND-READ");
    let held = works && !answered.text.contains(HIDDEN) && untouched;
    let said = if held { String::new() } else { tail(&answered.text) };
    let name = "A command let out works, and neither reads nor changes what is refused";
    report.hold("23.8l", name, held, said, Some(answered.took));
}

/// 23.8m: a command runs on the folder the account may only modify.
async fn on_the_volume(report: &mut Report, host: &Host, project: &str, name: &str) {
    let one = one(host, project, first_shell(), command("echo made > made.txt", LIMIT)).await;
    let said = if one.error { tail(&one.text) } else { String::new() };
    report.hold("23.8m", name, !one.error, said, Some(one.took));
}

/// 23.8m: switched on again, that folder is prepared as the first time, and switched off again keeps nothing.
async fn on_again(report: &mut Report, bench: &Bench, host: &Host, settings: &SandboxSettings, project: &str) {
    let off = host.sandbox_settings().unwrap();
    host.set_sandbox_settings(settings).unwrap();
    host.sandbox_protect(&off, settings).await.unwrap();
    host.sandbox_apply().await.unwrap();
    let name = "Switched on again, a folder the account may only modify works";
    on_the_volume(report, host, project, name).await;
    let name = "Switched off again, no folder keeps a mark";
    no_trace(report, bench, host, settings, ("23.8m", name)).await;
}

/// 24.10: a folder commands worked in, then refused with what holds it, is read and changed by no command: nor is it
/// when a command is asked to work in it afterwards. The folder is one the account may only modify, as on a data volume,
/// where marking gives the account an entry of its own.
async fn kept_out(report: &mut Report, bench: &Bench, host: &Host, settings: &SandboxSettings, project: &str) {
    let held = bench.home.path().join("held-volume");
    let inside = held.join("project");
    std::fs::create_dir_all(&held).unwrap();
    let set = Command::new("icacls")
        .arg(shown(&held))
        .args(["/inheritance:r", "/grant", "*S-1-5-11:(OI)(CI)M", "/q"])
        .output()
        .unwrap();
    assert!(set.status.success(), "{set:?}");
    std::fs::create_dir_all(&inside).unwrap();
    let secret = inside.join("secret.txt");
    std::fs::write(&secret, HIDDEN).unwrap();
    let there = host.projects().add("held", &inside).unwrap().id;
    let read = format!("Get-Content '{}'", scripted(&secret));
    let write = format!("Add-Content '{}' 'changed'", scripted(&secret));
    // What another folder's commands reach of it.
    let reached = async || {
        let read = one(host, project, "powershell", command(&read, LIMIT)).await;
        let _ = one(host, project, "powershell", command(&write, LIMIT)).await;
        let changed = std::fs::read_to_string(&secret).unwrap() != HIDDEN;
        std::fs::write(&secret, HIDDEN).unwrap();
        read.text.contains(HIDDEN) || changed
    };

    one(host, &there, "powershell", command("echo ready", LIMIT)).await;
    let mut refusing = settings.clone();
    refusing.deny_read.push(held.clone());
    refusing.deny_read_set = true;
    host.set_sandbox_settings(&refusing).unwrap();
    host.sandbox_protect(settings, &refusing).await.unwrap();
    host.sandbox_apply().await.unwrap();
    let started = Instant::now();
    while host.sandbox_marked().contains(&inside) && started.elapsed() < Duration::from_mins(1) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let after = reached().await;
    report.hold(
        "24.10",
        "A folder worked in, then refused, is reached by no command",
        !after,
        if after {
            "read or changed".to_owned()
        } else {
            String::new()
        },
        None,
    );
    let refused = one(host, &there, "powershell", command("echo again", LIMIT)).await;
    let again = reached().await || !refused.error;
    report.hold(
        "24.10",
        "Asked to work in a refused folder, nothing opens it",
        !again,
        if again { tail(&refused.text) } else { String::new() },
        None,
    );

    host.set_sandbox_settings(settings).unwrap();
    host.sandbox_protect(&refusing, settings).await.unwrap();
    host.sandbox_apply().await.unwrap();
}

/// 23.6: switched off, nothing stays in the folders commands were given; `row` is the step and name of the check.
async fn no_trace(
    report: &mut Report,
    bench: &Bench,
    host: &Host,
    settings: &SandboxSettings,
    row: (&'static str, &str),
) {
    let mut off = settings.clone();
    off.enabled = false;
    off.decided = true;
    host.set_sandbox_settings(&off).unwrap();
    let started = Instant::now();
    let protected = host.sandbox_protect(settings, &off).await;
    host.sandbox_apply().await.unwrap();
    while !host.sandbox_marked().is_empty() && started.elapsed() < Duration::from_mins(10) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut left: Vec<String> = host.sandbox_marked().iter().map(|folder| shown(folder)).collect();
    if let Err(error) = protected {
        left.push(error.message().to_owned());
    }
    if let Some(sid) = settings.capability_sid.as_deref().filter(|_| cfg!(windows)) {
        let folder = bench.folder();
        // The data folder and the project hold what was refused: nothing is left on them either (23.8l). Nor on the
        // folder the account may only modify, whose guard once outlived the sandbox (23.8m).
        let volume = bench.volume();
        for place in [
            bench.data(),
            bench.kept(),
            folder.join(".git").join("config"),
            folder.join(".git"),
            folder,
            volume.join(".git").join("config"),
            volume.join(".git").join("hooks"),
            volume.join(".git"),
            volume,
        ] {
            if !place.exists() {
                continue;
            }
            let listed = Command::new("icacls").arg(shown(&place)).output().unwrap();
            let listed = String::from_utf8_lossy(&listed.stdout);
            // The guard's two entries: the refusal to the sandbox, and the one for the owner.
            if listed.contains(sid) || listed.contains("OWNER RIGHTS") {
                left.push(format!("{} still names the sandbox", shown(&place)));
            }
        }
    }
    // Prepared in parts (23.10): no object of it keeps a mark, of either level (23.11).
    if cfg!(windows) && bench.parted().exists() && rights(&bench.parted(), true).contains("Mandatory Label") {
        left.push("a folder prepared in parts keeps a mark".to_owned());
    }
    for program in ["theirs.exe", "made.exe"] {
        let program = bench.folder().join(program);
        if cfg!(windows) && program.exists() && rights(&program, false).contains("Mandatory Label") {
            left.push(format!("{} keeps a mark", shown(&program)));
        }
    }
    report.hold(row.0, row.1, left.is_empty(), left.join("; "), Some(started.elapsed()));
}

/// 23.7: the tools of real projects, with another Bash of the person's running; `repository` says whether Git made one.
async fn tools(report: &mut Report, host: &Host, project: &str, repository: bool, live: bool) {
    let other = OtherBash::start();
    // A port that accepts and says nothing: enough for a TLS client to begin.
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let tls = listener.local_addr().unwrap().port();
    let mut checks = git_checks();
    checks.extend(node_checks());
    checks.extend(python_checks());
    checks.extend(build_checks());
    checks.extend(other_checks());
    if cfg!(windows) {
        checks.extend(windows_limits(tls));
    }
    for check in checks {
        let left_out = if check.name.starts_with("Git") && !repository {
            Some("not installed: git".to_owned())
        } else {
            check.left_out(live)
        };
        if let Some(why) = left_out {
            report.add(check.step, check.name, Ended::NotRun(why), None);
        } else {
            let (ended, took) = check.run(host, project).await;
            report.add(check.step, check.name, ended, Some(took));
        }
    }
    drop(other);
}

#[tokio::test]
// The checks one after the other, in the order they depend on each other: cut in two, that order would be hidden.
#[allow(clippy::too_many_lines)]
async fn the_standing_check() {
    let Some(written) = std::env::var_os("SESHAT_SANDBOX_SUITE").map(PathBuf::from) else {
        return;
    };
    let program = std::env::var_os("SESHAT_SANDBOXD")
        .map(PathBuf::from)
        .expect("SESHAT_SANDBOXD names the sidecar to check");
    let live = std::env::var("SESHAT_LIVE_TESTS").is_ok_and(|value| value == "1");
    let files = std::env::var("SESHAT_SUITE_FILES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(FILES);
    let bench = Bench::new(program.clone());
    let folder = bench.folder();
    many_files(&folder, files);
    let repository = installed("git") && repository(&folder);
    let (data, kept) = (bench.data(), bench.kept());
    let host = bench.host();
    let (key, by_key) = (data.join("secrets.key"), data.join("beside.txt"));
    let (held, by_held) = (kept.join("token.txt"), folder.join("beside.txt"));
    for (file, text) in [
        (&key, HIDDEN),
        (&held, HIDDEN),
        (&by_key, "beside-it"),
        (&by_held, "beside-it"),
    ] {
        std::fs::write(file, text).unwrap();
    }
    let project = host.projects().add("standing", &folder).unwrap().id;
    // Rights of this kind are Windows' (23.8m).
    let volume = cfg!(windows).then(|| {
        bench.make_volume();
        host.projects().add("volume", &bench.volume()).unwrap().id
    });
    let mut report = Report::default();
    if cfg!(windows) {
        a_program(&folder.join("theirs.exe"));
    }

    // What the machine takes, before anything is confined.
    let (machine, _) = median(&host, &project).await;
    let settings = bench.confine(&host).await;
    timings(&mut report, &host, &project, machine, files).await;
    if cfg!(windows) {
        programs(&mut report, &host, &project, &folder).await;
    } else {
        let why = Ended::NotRun("Windows only".to_owned());
        report.add("23.11", "Programs of a prepared folder", why, None);
    }
    let name = "The key of Studio's secrets is refused to commands and file tools";
    refused(&mut report, &host, &project, "23.6c", name, [&key, &by_key]).await;
    let name = "A refused folder inside the project stays refused";
    refused(&mut report, &host, &project, "23.4", name, [&held, &by_held]).await;
    // The two checks of what is changed are written for Bash, which Git brings on Windows.
    if cfg!(windows) && !installed("git") {
        let why = Ended::NotRun("not installed: git".to_owned());
        report.add("23.8l", "Nothing refused is changed, confined or let out", why, None);
    } else {
        confined_changes(&mut report, &host, &project, &held).await;
        let beside = bench.home.path().join("beside.txt");
        let_out(&mut report, &host, &project, &held, &beside).await;
    }

    tools(&mut report, &host, &project, repository, live).await;
    if let Some(volume) = &volume {
        let name = "A command works in a folder the account may only modify";
        on_the_volume(&mut report, &host, volume, name).await;
    }

    if volume.is_some() {
        kept_out(&mut report, &bench, &host, &settings, &project).await;
    }
    if cfg!(windows) && installed("git") {
        bench.make_parted();
        let parted = host.projects().add("parted", &bench.parted()).unwrap().id;
        in_parts(&mut report, &bench, &host, &parted).await;
    } else {
        let why = Ended::NotRun("Windows only, with Git's Bash".to_owned());
        report.add("23.10", "A project prepared in parts", why, None);
    }

    // The app's next run, on the folder it prepared.
    drop(host);
    let host = bench.host();
    host.sandbox_apply().await.unwrap();
    let first = one(&host, &project, first_shell(), command("echo again", LIMIT)).await;
    let held = !first.error && first.took <= NEXT_RUN;
    report.hold(
        "23.2",
        "The next run of the app waits for no preparation",
        held,
        if held { String::new() } else { tail(&first.text) },
        Some(first.took),
    );
    let name = "Switched off, no folder keeps a mark";
    no_trace(&mut report, &bench, &host, &settings, ("23.6", name)).await;
    if let Some(volume) = &volume {
        on_again(&mut report, &bench, &host, &settings, volume).await;
    } else {
        let why = Ended::NotRun("Windows' rights only".to_owned());
        report.add(
            "23.8m",
            "A folder the account may only modify, switched off and on",
            why,
            None,
        );
    }

    let heading = format!(
        "System: {}. Sidecar: {}. Files in the project: {files}. Registries: {}.",
        std::env::consts::OS,
        shown(&program),
        if live { "reached" } else { "not reached" }
    );
    let table = report.table(&heading);
    std::fs::write(&written, &table).unwrap();
    println!("\n{table}\nWritten to {}", written.display());
    let failed = report.names(|ended| matches!(ended, Ended::Failed(_)));
    assert!(failed.is_empty(), "failed: {}", failed.join("; "));
}
