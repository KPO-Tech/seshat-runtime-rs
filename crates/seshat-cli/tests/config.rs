//! The configuration file: every section read, a broken file reported with where it is wrong, the precedence of
//! flags and variables over it, and what it turns on.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
use seshat_agent_loop::permissions::Decision;
use seshat_cli::config::{EgressDefault, PermissionMode, SandboxLevel, SandboxProfile};
use seshat_cli::{Answers, Command, Config, Exit, Options, Provider, Sink, egress, parse, policy, prepare, run};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

const FULL: &str = r#"
provider = "openai"
model = "glm-4.7"
base_url = "https://api.z.ai/api/paas/v4"
api_key_env = "ZAI_KEY"
max_turns = 12
context = 50000

[permissions]
mode = "read-only"
allow = ["write_file(notes/*)"]
deny = ["bash(rm *)"]

[[mcp]]
name = "github"
command = "npx.cmd"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_TOKEN_FILE = "C:/secrets/token" }
timeout_secs = 30

[[mcp]]
name = "docs"
url = "https://mcp.example.com/mcp"
headers = { Authorization = "Bearer from-a-vault" }

[skills]
folders = ["skills", "C:/shared/skills"]

[sandbox]
program = "C:/tools/seshat-sandboxd.exe"
profile = "project"
capability_sid = "S-1-5-21-1"
deny_read = ["C:/Users/me/.ssh"]
require = "full"
allow_network = true

[egress]
default = "deny"
allow = ["api.z.ai", "*.github.com"]
deny = ["uploads.github.com"]
"#;

#[test]
fn every_section_is_read() {
    let config = Config::parse(FULL).unwrap();
    assert_eq!(config.provider.as_deref(), Some("openai"));
    assert_eq!((config.max_turns, config.context), (Some(12), Some(50_000)));
    let permissions = config.permissions.as_ref().unwrap();
    assert_eq!(permissions.mode, PermissionMode::ReadOnly);
    assert_eq!(permissions.deny, ["bash(rm *)"]);
    assert_eq!(config.mcp.len(), 2);
    assert_eq!(config.mcp[0].args, ["-y", "@modelcontextprotocol/server-github"]);
    assert_eq!(config.mcp[0].timeout_secs, Some(30));
    assert_eq!(config.mcp[1].url.as_deref(), Some("https://mcp.example.com/mcp"));
    assert_eq!(config.skills.as_ref().unwrap().folders.len(), 2);
    let sandbox = config.sandbox.as_ref().unwrap();
    assert_eq!(
        (sandbox.profile, sandbox.require, sandbox.allow_network),
        (SandboxProfile::Project, SandboxLevel::Full, true)
    );
    let egress = config.egress.as_ref().unwrap();
    assert_eq!(egress.default, EgressDefault::Deny);
    let policy = egress.policy();
    assert!(policy.check("https://api.z.ai/x").is_ok());
    assert!(policy.check("https://api.github.com/x").is_ok());
    assert!(policy.check("https://uploads.github.com/x").is_err());
    assert!(policy.check("https://evil.test/x").is_err());
    assert_eq!(
        Config::parse("").unwrap(),
        Config::default(),
        "an empty file is no setting"
    );
}

#[test]
fn a_broken_file_says_where() {
    let error = |text: &str| Config::parse(text).unwrap_err();
    let syntax = error("provider = \"openai\"\nmodel = \n");
    assert!(syntax.starts_with("line 2, column 9"), "{syntax}");
    let unknown = error("provider = \"openai\"\nmodle = \"x\"\n");
    assert!(
        unknown.starts_with("line 2, column 1") && unknown.contains("modle"),
        "{unknown}"
    );
    let mode = error("[permissions]\nmode = \"sometimes\"\n");
    assert!(mode.starts_with("line 2") && mode.contains("sometimes"), "{mode}");
    let kind = error("max_turns = \"many\"\n");
    assert!(kind.starts_with("line 1, column 13"), "{kind}");
    assert_eq!(
        error("[[mcp]]\nname = \"x\"\ncommand = \"a\"\nurl = \"http://b\"\n"),
        "[[mcp]] `x`: give `command` or `url`, one of them"
    );
    assert_eq!(
        error("[[mcp]]\nname = \"x\"\n"),
        "[[mcp]] `x`: give `command` or `url`, one of them"
    );
    assert_eq!(
        error("[[mcp]]\nname = \"x\"\ncommand = \"a\"\n[[mcp]]\nname = \"x\"\ncommand = \"b\"\n"),
        "[[mcp]] `x` is defined twice"
    );
    assert!(error("[sandbox]\nprogram = \"x\"\nprofile = \"project\"\n").contains("capability_sid"));
}

fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

fn read(words: &[&str], env: &HashMap<String, String>) -> Result<Command, String> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    parse(&words, |name| env.get(name).cloned())
}

fn run_options(words: &[&str], env: &HashMap<String, String>) -> Options {
    match read(words, env).unwrap() {
        Command::Run(options) => options,
        other => panic!("not a run: {other:?}"),
    }
}

fn home_with(config: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".seshat-rs")).unwrap();
    std::fs::write(home.path().join(".seshat-rs/config.toml"), config).unwrap();
    home
}

#[test]
fn flags_then_variables_then_the_file() {
    let home = home_with(FULL);
    let env = env_of(&[("SESHAT_HOME", home.path().to_str().unwrap()), ("ZAI_KEY", "zk-1")]);
    let from_file = run_options(&["hi"], &env);
    assert_eq!(from_file.provider, Provider::OpenAi);
    assert_eq!(
        (from_file.model.as_str(), from_file.base_url.as_str()),
        ("glm-4.7", "https://api.z.ai/api/paas/v4")
    );
    assert_eq!(
        from_file.api_key.as_deref(),
        Some("zk-1"),
        "the key from the variable the file names"
    );
    assert_eq!((from_file.max_turns, from_file.context), (12, 50_000));

    let mut env = env;
    env.insert("SESHAT_MODEL".into(), "from-env".into());
    env.insert("SESHAT_API_KEY".into(), "sk-env".into());
    let overridden = run_options(&["--model", "from-flag", "--max-turns", "3", "hi"], &env);
    assert_eq!((overridden.model.as_str(), overridden.max_turns), ("from-flag", 3));
    assert_eq!(overridden.api_key.as_deref(), Some("sk-env"));
    env.remove("SESHAT_MODEL");
    assert_eq!(run_options(&["hi"], &env).model, "glm-4.7");
    let flagged = {
        let mut env = env.clone();
        env.insert("SESHAT_MODEL".into(), "from-env".into());
        run_options(&["hi"], &env)
    };
    assert_eq!(flagged.model, "from-env", "a variable beats the file");
}

#[test]
fn a_named_file_must_exist_and_a_broken_one_stops_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let env = env_of(&[
        ("SESHAT_HOME", dir.path().to_str().unwrap()),
        ("SESHAT_PROVIDER", "scripted"),
    ]);
    assert!(read(&["hi"], &env).is_ok(), "no default file: no configuration");
    let missing = dir.path().join("nowhere.toml");
    let error = read(&["--config", missing.to_str().unwrap(), "hi"], &env).unwrap_err();
    assert!(error.contains("nowhere.toml"), "{error}");
    let broken = dir.path().join("broken.toml");
    std::fs::write(&broken, "[egress]\ndefault = \"maybe\"\n").unwrap();
    let error = read(&["--config", broken.to_str().unwrap(), "hi"], &env).unwrap_err();
    assert!(error.contains("broken.toml: line 2"), "{error}");
}

#[test]
fn the_file_s_permissions_apply_unless_auto() {
    let home =
        home_with("provider = \"scripted\"\n[permissions]\nmode = \"auto\"\ndeny = [\"write_file(secrets/*)\"]\n");
    let env = env_of(&[("SESHAT_HOME", home.path().to_str().unwrap())]);
    let options = run_options(&["hi"], &env);
    let rules = policy(&options);
    assert_eq!(
        rules.decide("write_file", &json!({"path": "secrets/key"}), false).0,
        Decision::Deny
    );
    assert_eq!(
        rules.decide("write_file", &json!({"path": "notes.txt"}), false).0,
        Decision::Allow
    );
    let auto = run_options(&["--auto", "hi"], &env);
    assert_eq!(
        policy(&auto)
            .decide("write_file", &json!({"path": "secrets/key"}), false)
            .0,
        Decision::Allow
    );
}

#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Buffer {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn configured(text: &str, dir: &Path) -> Options {
    let file = dir.join("config.toml");
    std::fs::write(&file, text).unwrap();
    let env = env_of(&[("SESHAT_HOME", dir.to_str().unwrap()), ("SESHAT_PROVIDER", "scripted")]);
    run_options(
        &["--config", file.to_str().unwrap(), "--dir", dir.to_str().unwrap(), "hi"],
        &env,
    )
}

#[tokio::test]
async fn skills_are_offered_and_a_broken_server_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let skill = dir.path().join("skills/notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\ndescription: Keeps notes.\n---\nWrite notes.\n",
    )
    .unwrap();
    let text = format!(
        "[skills]\nfolders = [\"{}\"]\n[[mcp]]\nname = \"ghost\"\ncommand = \"seshat-no-such-server\"\n",
        dir.path().join("skills").to_string_lossy().replace('\\', "/")
    );
    let options = configured(&text, dir.path());
    let err = Buffer::default();
    let sink: Sink = Arc::new(Mutex::new(err.clone()));
    let prepared = prepare(&options, &sink, &CancellationToken::new()).await.unwrap();
    assert!(
        prepared.instructions.contains("- notes: Keeps notes."),
        "{}",
        prepared.instructions
    );
    assert!(prepared.tools.get("skill").is_some());
    assert!(err.text().contains("[mcp `ghost` left out:"), "{}", err.text());
    assert!(prepared.tools.names().all(|name| !name.starts_with("mcp__")));
}

#[tokio::test]
async fn a_sandbox_that_does_not_start_stops_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let options = configured("[sandbox]\nprogram = \"seshat-no-such-sandboxd\"\n", dir.path());
    let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
    let error = prepare(&options, &sink, &CancellationToken::new()).await.unwrap_err();
    assert!(
        error.starts_with("the sandbox:") && error.contains("could not start"),
        "{error}"
    );
}

#[tokio::test]
async fn the_egress_and_permissions_of_the_file_reach_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let options = configured(
        "[egress]\ndefault = \"deny\"\nallow = [\"api.z.ai\"]\n[permissions]\nmode = \"auto\"\ndeny = [\"write_file(*)\"]\n",
        dir.path(),
    );
    assert!(egress(&options).check("https://api.z.ai/v1").is_ok());
    assert!(egress(&options).check("https://elsewhere.test/v1").is_err());

    let model: Arc<dyn Model> = Arc::new(ScriptedModel::new([
        Turn::tool_call("c1", "write_file", json!({"path": "x.txt", "content": "x"})),
        Turn::text("Could not."),
    ]));
    let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
    let err = Buffer::default();
    let prepared = prepare(&options, &sink, &CancellationToken::new()).await.unwrap();
    let exit = run(
        &options,
        model,
        prepared,
        Answers::Nobody,
        Arc::new(Mutex::new(Buffer::default())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        CancellationToken::new(),
    )
    .await;
    assert_eq!(exit, Exit::Finished);
    assert!(!dir.path().join("x.txt").exists(), "the file's deny rule held");
    assert!(err.text().contains("the rule `write_file(*)`"), "{}", err.text());
}

// ---- Web tools ----

#[test]
fn search_providers_come_from_the_file_or_the_usual_variables() {
    use seshat_cli::config::SearchKind;
    let home = home_with(
        "provider = \"scripted\"\n[[web.search]]\nkind = \"brave\"\nkey_env = \"MY_BRAVE\"\n\
         [[web.search]]\nkind = \"tavily\"\nkey_env = \"UNSET_TAVILY\"\n[[web.search]]\nkind = \"searxng\"\nurl = \"https://searx.test\"\n",
    );
    let env = env_of(&[
        ("SESHAT_HOME", home.path().to_str().unwrap()),
        ("MY_BRAVE", "bv-1"),
        ("TAVILY_API_KEY", "ignored"),
    ]);
    let options = run_options(&["hi"], &env);
    let kinds: Vec<SearchKind> = options.search.iter().map(|setting| setting.kind).collect();
    assert_eq!(
        kinds,
        [SearchKind::Brave, SearchKind::Searxng],
        "in order; one whose variable is unset left out"
    );
    assert_eq!(options.search[0].value, "bv-1");
    assert!(
        !format!("{:?}", options.search[0]).contains("bv-1"),
        "the key never shows in Debug"
    );

    let bare = tempfile::tempdir().unwrap();
    let env = env_of(&[
        ("SESHAT_HOME", bare.path().to_str().unwrap()),
        ("SESHAT_PROVIDER", "scripted"),
        ("TAVILY_API_KEY", "tv-1"),
        ("SEARXNG_URL", "https://searx.local"),
    ]);
    let kinds: Vec<SearchKind> = run_options(&["hi"], &env)
        .search
        .iter()
        .map(|setting| setting.kind)
        .collect();
    assert_eq!(
        kinds,
        [SearchKind::Tavily, SearchKind::Searxng],
        "without a list, the usual variables"
    );

    assert!(
        Config::parse("[[web.search]]\nkind = \"tavily\"\n")
            .unwrap_err()
            .contains("need `key_env`")
    );
    assert!(
        Config::parse("[[web.search]]\nkind = \"bing\"\nkey_env = \"X\"\n")
            .unwrap_err()
            .contains("bing")
    );
}

#[tokio::test]
async fn web_fetch_is_always_there_and_web_search_only_with_a_provider() {
    let dir = tempfile::tempdir().unwrap();
    let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
    let none = configured("", dir.path());
    let prepared = prepare(&none, &sink, &CancellationToken::new()).await.unwrap();
    assert!(prepared.tools.get("web_fetch").is_some());
    assert!(prepared.tools.get("web_search").is_none(), "no provider, no web_search");
    let some = configured(
        "[[web.search]]\nkind = \"searxng\"\nurl = \"https://searx.test\"\n",
        dir.path(),
    );
    let prepared = prepare(&some, &sink, &CancellationToken::new()).await.unwrap();
    assert!(prepared.tools.get("web_search").is_some());
}

#[tokio::test]
async fn the_shells_and_the_job_tools_are_offered() {
    let dir = tempfile::tempdir().unwrap();
    let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
    let prepared = prepare(&configured("", dir.path()), &sink, &CancellationToken::new())
        .await
        .unwrap();
    for name in ["job_output", "write_stdin", "job_kill"] {
        assert!(prepared.tools.get(name).is_some(), "{name}");
    }
    let shells: Vec<&str> = prepared
        .tools
        .names()
        .filter(|name| *name == "bash" || *name == "powershell")
        .collect();
    if cfg!(windows) {
        assert!(shells.contains(&"powershell"), "{shells:?}");
    } else {
        assert_eq!(shells, ["bash"]);
    }
    let shell = prepared.tools.get(shells[0]).unwrap();
    assert!(
        shell.spec().description.contains("run_in_background"),
        "{}",
        shell.spec().description
    );
}

#[tokio::test]
async fn memory_is_on_only_when_the_file_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
    for (text, on) in [
        ("", false),
        ("[memory]\n", false),
        ("[memory]\nenabled = false\n", false),
        ("[memory]\nenabled = true\nuser = \"anne\"\nmax_chars = 900\n", true),
    ] {
        let prepared = prepare(&configured(text, dir.path()), &sink, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(prepared.memory.is_some(), on, "{text:?}");
        if let Some(memory) = prepared.memory {
            assert_eq!((memory.user.as_str(), memory.max_chars), ("anne", 900));
            assert!(
                dir.path().join(".seshat-rs/sessions.db").exists(),
                "kept in the sessions file"
            );
        }
    }
    assert!(
        seshat_cli::config::Config::parse("[memory]\nenable = true\n").is_err(),
        "a misspelt key is refused"
    );
}

/// With `SESHAT_SANDBOXD` naming the sidecar binary: the sandbox's `deny_read` reaches the file tools of the run.
#[tokio::test]
async fn the_sandbox_s_deny_read_keeps_the_file_tools_out() {
    let Ok(program) = std::env::var("SESHAT_SANDBOXD") else {
        eprintln!("skipped: set SESHAT_SANDBOXD to the seshat-sandboxd binary to run it");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("secrets")).unwrap();
    std::fs::write(dir.path().join("secrets/key.txt"), "TOKEN=hunter2\n").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "public\n").unwrap();
    let program = program.replace('\\', "/");
    let options = configured(
        &format!("[sandbox]\nprogram = \"{program}\"\ndeny_read = [\"secrets\"]\n"),
        dir.path(),
    );
    let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
    let prepared = prepare(&options, &sink, &CancellationToken::new()).await.unwrap();
    let ctx = seshat_agent_tools::ToolContext::new(dir.path(), CancellationToken::new());
    let secret = prepared
        .tools
        .call("read_file", json!({"path": "secrets/key.txt"}), &ctx)
        .await;
    assert!(
        secret.is_error && secret.text_content().contains("kept out of reach"),
        "{}",
        secret.text_content()
    );
    let searched = prepared.tools.call("grep", json!({"pattern": "TOKEN"}), &ctx).await;
    assert!(
        !searched.text_content().contains("hunter2"),
        "{}",
        searched.text_content()
    );
    let notes = prepared
        .tools
        .call("read_file", json!({"path": "notes.txt"}), &ctx)
        .await;
    assert!(notes.text_content().contains("public"));
}
