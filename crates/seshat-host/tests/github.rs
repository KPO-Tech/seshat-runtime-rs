//! The GitHub module (22.1a) against a fake GitHub on a local port: signing in, renewing, reading a project's
//! repository, pages, the cache, the limits, and where the token may go.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seshat_core_egress::EgressPolicy;
use seshat_host::{
    CancellationToken, ConnectorEntry, ConnectorState, GitHubAgentAccess, GitHubApp, GitHubError, GitHubRead,
    GitHubSignIn, Host, McpServerConfig, McpTransport, Secrets,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// A request the fake received.
#[derive(Clone, Debug)]
struct Request {
    method: String,
    /// The path with its query.
    path: String,
    head: String,
    body: String,
    /// The fake's own address.
    base: String,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// What the fake answers.
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn reply(status: u16, body: impl Into<String>) -> Reply {
    Reply {
        status,
        headers: Vec::new(),
        body: body.into().into_bytes(),
    }
}

impl Reply {
    /// An answer that is not text.
    fn bytes(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body,
        }
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

struct Fake {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, path: &str) -> usize {
        self.requests().iter().filter(|r| r.path == path).count()
    }
}

/// A server that answers with `answer`, told how many times the same path was asked before.
async fn fake(answer: impl Fn(&Request, usize) -> Reply + Send + Sync + 'static) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<Request>::new()));
    let (log, base, answer) = (Arc::clone(&seen), url.clone(), Arc::new(answer));
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let (log, base, answer) = (Arc::clone(&log), base.clone(), Arc::clone(&answer));
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let mut buffer = [0u8; 4096];
                let request = loop {
                    let n = socket.read(&mut buffer).await.unwrap_or(0);
                    bytes.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&bytes);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|line| {
                                let (key, value) = line.split_once(':')?;
                                key.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse().ok())?
                            })
                            .unwrap_or(0);
                        if body.len() >= length || n == 0 {
                            let mut first = head.split_whitespace();
                            break Request {
                                method: first.next().unwrap_or_default().to_owned(),
                                path: first.next().unwrap_or_default().to_owned(),
                                head: head.to_owned(),
                                body: body.to_owned(),
                                base,
                            };
                        }
                    }
                    if n == 0 {
                        return;
                    }
                };
                let before = {
                    let mut log = log.lock().unwrap();
                    let before = log.iter().filter(|r| r.path == request.path).count();
                    log.push(request.clone());
                    before
                };
                let reply = answer(&request, before);
                let mut head = format!(
                    "HTTP/1.1 {} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n",
                    reply.status,
                    reply.body.len()
                );
                for (name, value) in &reply.headers {
                    let _ = write!(head, "{name}: {value}\r\n");
                }
                let mut answer = format!("{head}\r\n").into_bytes();
                answer.extend_from_slice(&reply.body);
                let _ = socket.write_all(&answer).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    Fake { url, seen }
}

/// Secrets in memory, so a test sees what is kept.
#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl Secrets for Memory {
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }
    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
        self.0.lock().unwrap().insert(name.to_owned(), value.to_owned());
        Ok(())
    }
    fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        Ok(self.0.lock().unwrap().remove(name).is_some())
    }
}

impl Memory {
    fn kept(&self) -> Option<String> {
        self.0.lock().unwrap().get("github:account").cloned()
    }
}

struct Setup {
    host: Host,
    secrets: Arc<Memory>,
    dir: tempfile::TempDir,
}

fn host_for(server: &Fake) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Memory::default());
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_secrets(Arc::clone(&secrets) as Arc<dyn Secrets>)
        .with_github_app(GitHubApp::new("Iv23liTest", "test-app"))
        .with_github_urls(format!("{}/", server.url), server.url.clone());
    Setup { host, secrets, dir }
}

const USER: &str = r#"{"login":"octo","name":"Octo Cat","avatar_url":"https://example.test/o.png"}"#;

fn code(server: &str) -> Reply {
    reply(
        200,
        format!(
            r#"{{"device_code":"dev-secret","user_code":"WDJB-MJHT","verification_uri":"{server}/login/device","expires_in":900,"interval":0}}"#
        ),
    )
}

fn tokens(access: &str, refresh: &str, expires_in: u64) -> Reply {
    reply(
        200,
        format!(
            r#"{{"access_token":"{access}","token_type":"bearer","expires_in":{expires_in},"refresh_token":"{refresh}","refresh_token_expires_in":15897600,"scope":""}}"#
        ),
    )
}

fn error_word(word: &str) -> Reply {
    reply(200, format!(r#"{{"error":"{word}"}}"#))
}

/// A project of `host` whose folder is a git repository with these remotes.
fn project(setup: &Setup, name: &str, remotes: &[(&str, &str)]) -> String {
    let folder = setup.dir.path().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&folder)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    for (remote, address) in remotes {
        git(&["remote", "add", remote, address]);
    }
    setup.host.projects().add(name, Path::new(&folder)).unwrap().id
}

const REPOSITORY: &str = r#"{"owner":{"login":"o"},"name":"r","full_name":"o/r","description":"","private":true,"default_branch":"main","html_url":"https://github.com/o/r","permissions":{"admin":false,"push":true,"pull":true}}"#;

async fn with_token(setup: &Setup) {
    setup.host.github().sign_in_with_token("ghp_pasted").await.unwrap();
}

#[tokio::test]
async fn the_device_flow_waits_for_the_person_then_keeps_the_account() {
    let server = fake(|request, before| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" if before == 0 => error_word("authorization_pending"),
        "/login/oauth/access_token" => tokens("ghu_access", "ghr_refresh", 28_800),
        "/user" => reply(200, USER),
        _ => reply(404, "{}"),
    })
    .await;
    let setup = host_for(&server);
    assert_eq!(setup.host.github().account().unwrap(), None);

    let started = setup.host.github().start_sign_in().await.unwrap();
    assert_eq!(started.user_code, "WDJB-MJHT");
    assert_eq!(started.verification_url, format!("{}/login/device", server.url));
    assert!(!format!("{started:?}").contains("dev-secret"), "{started:?}");
    let account = setup
        .host
        .github()
        .finish_sign_in(&started, &CancellationToken::new())
        .await
        .unwrap();

    assert_eq!((account.login.as_str(), account.method), ("octo", GitHubSignIn::App));
    assert_eq!(setup.host.github().account().unwrap(), Some(account.clone()));
    let shown = format!("{account:?} {}", serde_json::to_string(&account).unwrap());
    assert!(!shown.contains("ghu_") && !shown.contains("ghr_"), "{shown}");
    let kept = setup.secrets.kept().unwrap();
    assert!(kept.contains("ghu_access") && kept.contains("ghr_refresh"), "{kept}");

    let asked = server.requests();
    assert_eq!(asked[0].method, "POST");
    assert_eq!(asked[0].body, "client_id=Iv23liTest");
    assert!(asked[1].body.contains("device_code=dev-secret"), "{}", asked[1].body);
    assert!(
        asked[1]
            .body
            .contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"),
        "{}",
        asked[1].body
    );
    assert!(asked.iter().all(|r| !r.body.contains("client_secret")));
    assert_eq!(server.count("/login/oauth/access_token"), 2);
    let user = asked.last().unwrap();
    assert_eq!(user.header("authorization"), Some("Bearer ghu_access"));
    assert_eq!(user.header("x-github-api-version"), Some("2022-11-28"));
    assert_eq!(user.header("accept"), Some("application/vnd.github+json"));
    assert_eq!(user.header("user-agent"), Some("seshat"));

    assert!(setup.host.github().sign_out().await.unwrap());
    assert_eq!(setup.host.github().account().unwrap(), None);
    assert_eq!(setup.secrets.kept(), None);
    assert!(!setup.host.github().sign_out().await.unwrap());
}

#[tokio::test]
async fn slow_down_makes_the_next_question_wait_longer() {
    let server = fake(|request, before| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" if before == 0 => error_word("slow_down"),
        "/login/oauth/access_token" => tokens("ghu_a", "ghr_r", 28_800),
        _ => reply(200, USER),
    })
    .await;
    let setup = host_for(&server);
    let started = setup.host.github().start_sign_in().await.unwrap();
    let at = Instant::now();
    setup
        .host
        .github()
        .finish_sign_in(&started, &CancellationToken::new())
        .await
        .unwrap();
    assert!(at.elapsed() >= Duration::from_secs(5), "{:?}", at.elapsed());
}

#[tokio::test]
async fn a_sign_in_that_does_not_end_says_why_and_keeps_nothing() {
    for (word, expect) in [
        ("expired_token", "expired"),
        ("token_expired", "expired"),
        ("access_denied", "refused"),
        ("device_flow_disabled", "not enabled"),
        ("something_else", "something_else"),
    ] {
        let server = fake(move |request, _| match request.path.as_str() {
            "/login/device/code" => code(&request.base),
            _ => error_word(word),
        })
        .await;
        let setup = host_for(&server);
        let started = setup.host.github().start_sign_in().await.unwrap();
        let failure = setup
            .host
            .github()
            .finish_sign_in(&started, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(failure.kind(), "sign_in", "{word}: {failure}");
        assert!(failure.to_string().contains(expect), "{word}: {failure}");
        assert_eq!(setup.secrets.kept(), None);
    }
}

#[tokio::test]
async fn a_sign_in_cannot_start_without_an_app_or_with_a_page_that_is_not_githubs() {
    let server = fake(|_, _| reply(404, r#"{"error":"Not Found"}"#)).await;
    let setup = host_for(&server);
    let unknown = setup.host.github().start_sign_in().await.unwrap_err();
    assert!(unknown.to_string().contains("client id"), "{unknown}");

    let dir = tempfile::tempdir().unwrap();
    let bare = Host::open(dir.path()).unwrap();
    assert_eq!(
        bare.github().start_sign_in().await.unwrap_err(),
        GitHubError::NotConfigured
    );

    let elsewhere = fake(|_, _| code("https://evil.example")).await;
    let setup = host_for(&elsewhere);
    let refused = setup.host.github().start_sign_in().await.unwrap_err();
    assert!(refused.to_string().contains("not its own"), "{refused}");
}

#[tokio::test]
async fn a_cancelled_or_overtaken_sign_in_writes_nothing() {
    let server = fake(|request, _| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" => error_word("authorization_pending"),
        _ => reply(200, USER),
    })
    .await;
    let setup = host_for(&server);
    let started = setup.host.github().start_sign_in().await.unwrap();
    let cancel = CancellationToken::new();
    let waiting = setup.host.github().finish_sign_in(&started, &cancel);
    let stop = async {
        tokio::time::sleep(Duration::from_millis(250)).await;
        cancel.cancel();
    };
    let (ended, ()) = tokio::join!(waiting, stop);
    assert_eq!(ended.unwrap_err(), GitHubError::Cancelled);

    // The person connected with a token while a code was waiting: the code does not replace it.
    let server = fake(|request, _| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" => tokens("ghu_late", "ghr_late", 28_800),
        _ => reply(200, USER),
    })
    .await;
    let setup = host_for(&server);
    let started = setup.host.github().start_sign_in().await.unwrap();
    with_token(&setup).await;
    let ended = setup
        .host
        .github()
        .finish_sign_in(&started, &CancellationToken::new())
        .await;
    assert_eq!(ended.unwrap_err(), GitHubError::Cancelled);
    assert!(setup.secrets.kept().unwrap().contains("ghp_pasted"));
}

#[tokio::test]
async fn a_pasted_token_is_checked_before_it_is_kept() {
    let server = fake(|request, _| {
        if request.header("authorization") == Some("Bearer ghp_good") {
            reply(200, USER)
        } else {
            reply(401, r#"{"message":"Bad credentials ghp_bad"}"#)
        }
    })
    .await;
    let setup = host_for(&server);
    for bad in ["ghp_bad", "", "  ", "two words"] {
        let failure = setup.host.github().sign_in_with_token(bad).await.unwrap_err();
        assert!(!format!("{failure} {failure:?}").contains("ghp_bad"), "{failure:?}");
        assert_eq!(setup.secrets.kept(), None, "{bad}");
    }
    assert_eq!(server.requests().len(), 1, "only a token that looks like one is sent");
    let account = setup.host.github().sign_in_with_token(" ghp_good\n").await.unwrap();
    assert_eq!(account.method, GitHubSignIn::Token);
}

/// Connects through the device flow with a token that ends in `expires_in` seconds.
async fn connected(server: &Fake) -> Setup {
    let setup = host_for(server);
    let started = setup.host.github().start_sign_in().await.unwrap();
    setup
        .host
        .github()
        .finish_sign_in(&started, &CancellationToken::new())
        .await
        .unwrap();
    setup
}

/// A fake whose first tokens end in `expires_in` seconds and whose renewal answers `renewal`.
async fn renewing(expires_in: u64, renewal: fn() -> Reply) -> Fake {
    fake(move |request, _| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" if request.body.contains("grant_type=refresh_token") => renewal(),
        "/login/oauth/access_token" => tokens("ghu_old", "ghr_old", expires_in),
        "/user" => reply(200, USER),
        "/repos/o/r" => reply(200, REPOSITORY),
        _ => reply(404, "{}"),
    })
    .await
}

#[tokio::test]
async fn a_token_about_to_end_is_renewed_once_and_without_a_secret() {
    let server = renewing(10, || tokens("ghu_new", "ghr_new", 28_800)).await;
    let setup = connected(&server).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r.git")]);
    let cancel = CancellationToken::new();
    let (one, two) = tokio::join!(
        setup.host.github().project_repository(&id, &cancel),
        setup.host.github().project_repository(&id, &cancel),
    );
    assert!(one.unwrap().repository.is_some() && two.unwrap().repository.is_some());
    let renewals: Vec<Request> = server
        .requests()
        .into_iter()
        .filter(|r| r.body.contains("grant_type=refresh_token"))
        .collect();
    assert_eq!(renewals.len(), 1, "a refresh token is used once");
    assert!(renewals[0].body.contains("refresh_token=ghr_old"));
    assert!(!renewals[0].body.contains("client_secret"));
    assert!(
        server
            .requests()
            .iter()
            .filter(|r| r.path == "/repos/o/r")
            .all(|r| r.header("authorization") == Some("Bearer ghu_new"))
    );
    let kept = setup.secrets.kept().unwrap();
    assert!(kept.contains("ghr_new") && !kept.contains("ghr_old"), "{kept}");
}

#[tokio::test]
async fn a_refused_renewal_forgets_the_account_and_a_failed_one_keeps_it() {
    let server = renewing(10, || error_word("bad_refresh_token")).await;
    let setup = connected(&server).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r.git")]);
    let cancel = CancellationToken::new();
    let failure = setup.host.github().project_repository(&id, &cancel).await.unwrap_err();
    assert_eq!(failure, GitHubError::ConnectionEnded);
    assert_eq!(setup.secrets.kept(), None);
    assert_eq!(
        setup.host.github().branches(&id, &cancel).await.unwrap_err(),
        GitHubError::SignedOut
    );

    // GitHub is down while the token still works: the call goes on with it.
    let server = renewing(200, || reply(503, "{}")).await;
    let setup = connected(&server).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r.git")]);
    let read = setup.host.github().project_repository(&id, &cancel).await.unwrap();
    assert!(read.repository.is_some());
    assert!(setup.secrets.kept().unwrap().contains("ghr_old"));

    // And once it has ended, the failure is said, the account kept for later.
    let server = renewing(0, || reply(503, "{}")).await;
    let setup = connected(&server).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r.git")]);
    let failure = setup.host.github().project_repository(&id, &cancel).await.unwrap_err();
    assert_eq!(failure.kind(), "unexpected", "{failure}");
    assert!(setup.secrets.kept().is_some());
}

#[tokio::test]
async fn a_projects_repository_is_read_from_its_origin() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r" => reply(200, REPOSITORY),
        _ => reply(404, r#"{"message":"Not Found"}"#),
    })
    .await;
    let setup = host_for(&server);
    with_token(&setup).await;
    let cancel = CancellationToken::new();
    let id = project(
        &setup,
        "with-origin",
        &[
            ("upstream", "git@github.com:them/project.git"),
            ("origin", "https://me:ghp_in_address@github.com/o/r.git"),
        ],
    );
    let read = setup.host.github().project_repository(&id, &cancel).await.unwrap();
    let repository = read.repository.clone().unwrap();
    assert_eq!(
        (repository.full_name.as_str(), repository.default_branch.as_str()),
        ("o/r", "main")
    );
    assert!(repository.rights.unwrap().push && repository.description.is_none());
    assert_eq!(read.remote.as_ref().unwrap().name, "origin");
    assert_eq!(read.other_remotes.len(), 1);
    assert!(read.problem.is_none());
    assert!(!serde_json::to_string(&read).unwrap().contains("ghp_in_address"));
    assert!(server.requests().iter().all(|r| !r.head.contains("ghp_in_address")));

    // A repository GitHub does not show, with a pasted token: no app to install.
    let hidden = project(&setup, "hidden", &[("origin", "https://github.com/o/hidden")]);
    let problem = setup
        .host
        .github()
        .project_repository(&hidden, &cancel)
        .await
        .unwrap()
        .problem
        .unwrap();
    assert_eq!((problem.kind, problem.install_url), ("not_accessible", None));
}

#[tokio::test]
async fn a_repository_hidden_from_the_app_says_where_to_install_it() {
    let server = renewing(28_800, || reply(500, "{}")).await;
    let setup = connected(&server).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/other")]);
    let problem = setup
        .host
        .github()
        .project_repository(&id, &CancellationToken::new())
        .await
        .unwrap()
        .problem
        .unwrap();
    assert_eq!(problem.kind, "not_accessible");
    assert_eq!(
        problem.install_url,
        Some(format!("{}/apps/test-app/installations/new", server.url))
    );
}

#[tokio::test]
async fn a_project_with_no_github_repository_says_why_without_asking_github() {
    let server = fake(|_, _| reply(200, USER)).await;
    let setup = host_for(&server);
    let cancel = CancellationToken::new();
    let plain = setup.dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let plain = setup.host.projects().add("plain", &plain).unwrap().id;
    let elsewhere = project(&setup, "elsewhere", &[("origin", "https://gitlab.com/o/r.git")]);
    let two = project(
        &setup,
        "two",
        &[("a", "https://github.com/o/a"), ("b", "https://github.com/o/b")],
    );
    for (id, kind) in [
        (&plain, "not_a_git_repository"),
        (&elsewhere, "no_remote"),
        (&two, "several_remotes"),
    ] {
        let read = setup.host.github().project_repository(id, &cancel).await.unwrap();
        assert_eq!(read.problem.unwrap().kind, kind);
        assert!(read.repository.is_none());
        let failure = setup.host.github().branches(id, &cancel).await.unwrap_err();
        assert_eq!(failure.kind(), "no_repository", "{failure}");
    }
    assert!(server.requests().is_empty());
    let unknown = setup.host.github().project_repository("nope", &cancel).await;
    assert_eq!(unknown.unwrap_err().kind(), "not_found");
}

fn branch(name: &str) -> String {
    format!(r#"{{"name":"{name}","commit":{{"sha":"{name}-sha"}},"protected":false}}"#)
}

#[tokio::test]
async fn every_page_is_read_and_an_unchanged_one_comes_from_the_cache() {
    let server = fake(|request, before| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/branches?per_page=100" if before == 0 => reply(200, format!("[{}]", branch("main")))
            .with("etag", "\"one\"")
            .with(
                "link",
                format!(r#"<{}/repositories/1/branches?page=2>; rel="next""#, request.base),
            ),
        "/repositories/1/branches?page=2" if before == 0 => {
            reply(200, format!("[{}]", branch("dev"))).with("etag", "\"two\"")
        }
        "/repos/o/r/branches?per_page=100" | "/repositories/1/branches?page=2" => reply(304, ""),
        _ => reply(404, "{}"),
    })
    .await;
    let setup = host_for(&server);
    with_token(&setup).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r")]);
    let cancel = CancellationToken::new();
    let first = setup.host.github().branches(&id, &cancel).await.unwrap();
    let again = setup.host.github().branches(&id, &cancel).await.unwrap();
    assert_eq!(first, again);
    let names: Vec<&str> = first.items.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["main", "dev"]);
    assert!(!first.truncated);
    let conditions: Vec<Option<String>> = server
        .requests()
        .iter()
        .skip(1)
        .map(|r| r.header("if-none-match").map(str::to_owned))
        .collect();
    assert_eq!(
        conditions,
        [None, None, Some("\"one\"".to_owned()), Some("\"two\"".to_owned())]
    );

    // Another connection starts with an empty cache.
    with_token(&setup).await;
    let _ = setup.host.github().branches(&id, &cancel).await;
    assert_eq!(server.requests().last().unwrap().header("if-none-match"), None);
}

#[tokio::test]
async fn a_list_that_never_ends_is_cut_and_said_so() {
    let server = fake(|request, _| {
        if request.path == "/user" {
            return reply(200, USER);
        }
        reply(200, format!("[{}]", branch("b"))).with(
            "link",
            format!(r#"<{}/repos/o/r/branches?more>; rel="next""#, request.base),
        )
    })
    .await;
    let setup = host_for(&server);
    with_token(&setup).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r")]);
    let page = setup
        .host
        .github()
        .branches(&id, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!((page.items.len(), page.truncated), (10, true));
}

#[tokio::test]
async fn the_token_never_goes_to_another_address() {
    let stranger = fake(|_, _| reply(200, "[]")).await;
    let elsewhere = stranger.url.clone();
    let server = fake(move |request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/moved" => reply(301, "").with("location", "/repositories/7"),
        "/repositories/7" => reply(200, REPOSITORY),
        "/repos/o/away" => reply(302, "").with("location", format!("{elsewhere}/steal")),
        _ => reply(200, "[]").with("link", format!(r#"<{elsewhere}/steal>; rel="next""#)),
    })
    .await;
    let setup = host_for(&server);
    with_token(&setup).await;
    let cancel = CancellationToken::new();
    let moved = project(&setup, "moved", &[("origin", "https://github.com/o/moved")]);
    let read = setup.host.github().project_repository(&moved, &cancel).await.unwrap();
    assert!(
        read.repository.is_some(),
        "a redirect on the API's own address is followed"
    );

    let away = project(&setup, "away", &[("origin", "https://github.com/o/away")]);
    let redirected = setup
        .host
        .github()
        .project_repository(&away, &cancel)
        .await
        .unwrap_err();
    assert!(redirected.to_string().contains("not followed"), "{redirected}");
    let linked = setup.host.github().branches(&away, &cancel).await.unwrap_err();
    assert!(linked.to_string().contains("not followed"), "{linked}");
    assert!(stranger.requests().is_empty(), "{:?}", stranger.requests());
}

#[tokio::test]
async fn a_rate_limit_stops_the_requests_until_its_time() {
    for limited in [
        || {
            reply(403, r#"{"message":"API rate limit exceeded"}"#)
                .with("x-ratelimit-remaining", "0")
                .with("x-ratelimit-reset", "9999999999")
        },
        || reply(429, "{}").with("retry-after", "120"),
    ] {
        let server = fake(move |request, _| match request.path.as_str() {
            "/user" => reply(200, USER),
            _ => limited(),
        })
        .await;
        let setup = host_for(&server);
        with_token(&setup).await;
        let id = project(&setup, "p", &[("origin", "https://github.com/o/r")]);
        let cancel = CancellationToken::new();
        let first = setup.host.github().branches(&id, &cancel).await.unwrap_err();
        let second = setup.host.github().branches(&id, &cancel).await.unwrap_err();
        assert!(matches!(first, GitHubError::RateLimited { .. }), "{first:?}");
        assert_eq!(first, second);
        assert!(first.to_string().contains("try again in"), "{first}");
        assert_eq!(server.requests().len(), 2, "the second call sent nothing");
        // Another connection is not held by the limit of the one before.
        with_token(&setup).await;
        assert_eq!(server.requests().len(), 3);
    }
}

#[tokio::test]
async fn each_refusal_has_its_own_kind() {
    for (status, kind) in [(401, "token_refused"), (403, "forbidden"), (500, "unexpected")] {
        let server = fake(move |request, _| match request.path.as_str() {
            "/user" => reply(200, USER),
            _ => reply(status, r#"{"message":"no, ghp_pasted"}"#),
        })
        .await;
        let setup = host_for(&server);
        with_token(&setup).await;
        let id = project(&setup, "p", &[("origin", "https://github.com/o/r")]);
        let failure = setup
            .host
            .github()
            .branches(&id, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(failure.kind(), kind, "{failure}");
        assert!(!format!("{failure} {failure:?}").contains("ghp_pasted"), "{failure:?}");
    }
}

#[tokio::test]
async fn the_egress_policy_and_a_cancel_are_obeyed() {
    let server = fake(|_, _| reply(200, USER)).await;
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path())
        .unwrap()
        .with_egress(Arc::new(EgressPolicy::deny_all()))
        .with_github_urls(server.url.clone(), server.url.clone());
    let failure = host.github().sign_in_with_token("ghp_x").await.unwrap_err();
    assert_eq!(failure.kind(), "blocked", "{failure}");
    assert!(server.requests().is_empty());

    let setup = host_for(&server);
    with_token(&setup).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r")]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let failure = setup.host.github().branches(&id, &cancel).await.unwrap_err();
    assert_eq!(failure, GitHubError::Cancelled);
}

/// One installation as GitHub lists it.
fn installation(id: u64, login: &str, kind: &str, selection: &str, page: &str, suspended: bool) -> String {
    let suspended = if suspended { r#""2026-11-01T00:00:00Z""# } else { "null" };
    format!(
        r#"{{"id":{id},"account":{{"login":"{login}","type":"{kind}","avatar_url":"https://avatars.example/{login}"}},"repository_selection":"{selection}","html_url":"{page}","suspended_at":{suspended}}}"#
    )
}

fn installed(repositories: &[&str]) -> Reply {
    let list: Vec<String> = repositories
        .iter()
        .map(|name| format!(r#"{{"full_name":"{name}","private":true}}"#))
        .collect();
    reply(
        200,
        format!(
            r#"{{"total_count":{},"repositories":[{}]}}"#,
            list.len(),
            list.join(",")
        ),
    )
}

/// An account on its own and two organizations, one of them suspended. Each list is unchanged when asked again.
async fn installations_server() -> Fake {
    fake(|request, before| {
        let base = &request.base;
        match request.path.as_str() {
            "/login/device/code" => code(base),
            "/login/oauth/access_token" => tokens("ghu_a", "ghr_r", 28_800),
            "/user" => reply(200, USER),
            _ if before > 0 => reply(304, ""),
            "/user/installations?per_page=100" => reply(
                200,
                format!(
                    r#"{{"total_count":3,"installations":[{},{},{}]}}"#,
                    installation(3, "Zed", "Organization", "all", &format!("{base}/org/Zed/3"), true),
                    installation(
                        2,
                        "Acme",
                        "Organization",
                        "selected",
                        &format!("{base}/org/Acme/2"),
                        false
                    ),
                    installation(1, "octo", "User", "all", "https://evil.example/settings", false),
                ),
            )
            .with("etag", "\"i\""),
            "/user/installations/1/repositories?per_page=100" => installed(&["octo/Site"])
                .with("etag", "\"a\"")
                .with("link", format!(r#"<{base}/user/installations/1/more>; rel="next""#)),
            "/user/installations/1/more" => installed(&["octo/app"]).with("etag", "\"b\""),
            "/user/installations/2/repositories?per_page=100" => installed(&["Acme/api"]).with("etag", "\"c\""),
            _ => reply(404, "{}"),
        }
    })
    .await
}

#[tokio::test]
async fn the_installations_are_read_page_by_page_and_their_pages_are_githubs_own() {
    let server = installations_server().await;
    let setup = connected(&server).await;
    let cancel = CancellationToken::new();
    let found = setup.host.github().installations(&cancel).await.unwrap().unwrap();

    assert_eq!(
        found.install_url,
        format!("{}/apps/test-app/installations/new", server.url)
    );
    let accounts: Vec<(&str, bool)> = found
        .items
        .iter()
        .map(|i| (i.account.as_str(), i.organization))
        .collect();
    assert_eq!(accounts, [("octo", false), ("Acme", true), ("Zed", true)]);
    let (person, acme, zed) = (&found.items[0], &found.items[1], &found.items[2]);
    let names: Vec<&str> = person.repositories.iter().map(|r| r.full_name.as_str()).collect();
    assert_eq!(names, ["octo/app", "octo/Site"]);
    assert!(person.all_repositories && !person.truncated);
    assert_eq!(
        person.manage_url, found.install_url,
        "an address elsewhere is not offered"
    );
    assert_eq!(acme.manage_url, format!("{}/org/Acme/2", server.url));
    assert!(!acme.all_repositories);
    assert!(zed.suspended && zed.repositories.is_empty() && zed.problem.is_none());
    assert_eq!(server.count("/user/installations/3/repositories?per_page=100"), 0);

    // Asked again, every list is unchanged and comes from the cache.
    let again = setup.host.github().installations(&cancel).await.unwrap().unwrap();
    assert_eq!(again, found);
    // The four lists of the second reading each said what was kept.
    let requests = server.requests();
    let conditions: Vec<Option<&str>> = requests[requests.len() - 4..]
        .iter()
        .map(|r| r.header("if-none-match"))
        .collect();
    assert_eq!(conditions, [Some("\"i\""), Some("\"c\""), Some("\"a\""), Some("\"b\"")]);
}

#[tokio::test]
async fn each_project_says_whether_it_is_reached_and_where_to_give_access() {
    let server = installations_server().await;
    let setup = connected(&server).await;
    let listed = project(&setup, "listed", &[("origin", "https://github.com/Octo/site.git")]);
    project(&setup, "left-out", &[("origin", "https://github.com/acme/web")]);
    project(&setup, "elsewhere", &[("origin", "https://github.com/other/x")]);
    project(&setup, "suspended", &[("origin", "https://github.com/zed/tool")]);
    project(&setup, "not-github", &[("origin", "https://gitlab.com/o/r")]);
    let archived = project(&setup, "archived", &[("origin", "https://github.com/octo/app")]);
    let change = serde_json::from_value(serde_json::json!({"archived": true})).unwrap();
    setup.host.projects().update(&archived, change).unwrap();

    let github = setup.host.github();
    let found = github.installations(&CancellationToken::new()).await.unwrap().unwrap();
    let reach = github.project_access(&found).await.unwrap();

    let told: Vec<(&str, bool, Option<&str>)> = reach
        .iter()
        .map(|p| (p.name.as_str(), p.reachable, p.grant_url.as_deref()))
        .collect();
    let acme = format!("{}/org/Acme/2", server.url);
    let zed = format!("{}/org/Zed/3", server.url);
    assert_eq!(
        told,
        [
            ("listed", true, None),
            ("left-out", false, Some(acme.as_str())),
            ("elsewhere", false, Some(found.install_url.as_str())),
            ("suspended", false, Some(zed.as_str())),
        ]
    );
    assert_eq!(
        (reach[0].project.as_str(), reach[0].repository.as_str()),
        (listed.as_str(), "Octo/site")
    );
}

#[tokio::test]
async fn one_installation_that_cannot_be_listed_hides_no_other_and_a_long_one_still_covers_its_account() {
    let server = fake(|request, _| {
        let base = &request.base;
        match request.path.as_str() {
            "/login/device/code" => code(base),
            "/login/oauth/access_token" => tokens("ghu_a", "ghr_r", 28_800),
            "/user" => reply(200, USER),
            "/user/installations?per_page=100" => reply(
                200,
                format!(
                    r#"{{"installations":[{},{}]}}"#,
                    installation(1, "big", "Organization", "all", &format!("{base}/org/big/1"), false),
                    installation(
                        2,
                        "locked",
                        "Organization",
                        "all",
                        &format!("{base}/org/locked/2"),
                        false
                    ),
                ),
            ),
            "/user/installations/2/repositories?per_page=100" => reply(403, r#"{"message":"SAML enforcement"}"#),
            // Always one more page.
            _ => installed(&["big/one"]).with("link", format!(r#"<{base}/user/installations/1/more>; rel="next""#)),
        }
    })
    .await;
    let setup = connected(&server).await;
    project(&setup, "far", &[("origin", "https://github.com/big/the-thousandth")]);
    let github = setup.host.github();
    let found = github.installations(&CancellationToken::new()).await.unwrap().unwrap();
    assert!(found.items[0].truncated);
    assert_eq!(found.items[1].problem.as_deref(), Some("SAML enforcement"));
    assert!(github.project_access(&found).await.unwrap()[0].reachable);
}

#[tokio::test]
async fn nothing_installed_is_an_empty_list_and_a_token_has_no_installation() {
    let server = fake(|request, _| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" => tokens("ghu_a", "ghr_r", 28_800),
        "/user" => reply(200, USER),
        _ => reply(200, r#"{"total_count":0,"installations":[]}"#),
    })
    .await;
    let cancel = CancellationToken::new();
    let setup = connected(&server).await;
    let found = setup.host.github().installations(&cancel).await.unwrap().unwrap();
    assert!(found.items.is_empty() && !found.truncated);

    let setup = host_for(&server);
    assert_eq!(
        setup.host.github().installations(&cancel).await.unwrap_err(),
        GitHubError::SignedOut
    );
    with_token(&setup).await;
    let before = server.requests().len();
    assert_eq!(setup.host.github().installations(&cancel).await.unwrap(), None);
    assert_eq!(server.requests().len(), before, "a token asks for no installation");
}

/// One answer of a small MCP server: a tool that reads and one that merges.
fn mcp_answer(request: &Request) -> Reply {
    let message: serde_json::Value = serde_json::from_str(&request.body).unwrap_or_default();
    let result = match message["method"].as_str() {
        Some("initialize") => serde_json::json!({
            "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "github"}
        }),
        Some("tools/list") => serde_json::json!({"tools": [
            {"name": "list_issues", "description": "Lists issues.", "annotations": {"readOnlyHint": true}},
            {"name": "merge_pull_request", "description": "Merges."},
        ]}),
        _ => return reply(202, ""),
    };
    reply(
        200,
        serde_json::json!({"jsonrpc": "2.0", "id": message["id"], "result": result}).to_string(),
    )
}

/// A GitHub with its MCP server, whose first token ends in `expires_in` seconds.
async fn with_mcp(expires_in: u64) -> Fake {
    fake(move |request, _| match request.path.as_str() {
        "/login/device/code" => code(&request.base),
        "/login/oauth/access_token" if request.body.contains("grant_type=refresh_token") => {
            tokens("ghu_renewed", "ghr_renewed", 28_800)
        }
        "/login/oauth/access_token" => tokens("ghu_first", "ghr_first", expires_in),
        "/user" => reply(200, USER),
        "/mcp" | "/mine" => mcp_answer(request),
        _ => reply(404, "{}"),
    })
    .await
}

/// A host that offers GitHub's connector, served by the account.
fn host_with_connector(server: &Fake) -> Setup {
    let mut setup = host_for(server);
    let entry = ConnectorEntry::new(
        "github",
        "GitHub",
        "GitHub",
        "productivity",
        "Token",
        format!("{}/mcp", server.url),
    )
    .github_account();
    setup.host = setup.host.with_connectors(vec![entry]);
    setup
}

async fn sign_in(setup: &Setup) {
    let started = setup.host.github().start_sign_in().await.unwrap();
    setup
        .host
        .github()
        .finish_sign_in(&started, &CancellationToken::new())
        .await
        .unwrap();
}

/// The connector as the page reads it, and the names of the tools the agent has.
fn state(setup: &Setup) -> (ConnectorState, Vec<String>) {
    let connector = setup.host.connectors().list().unwrap().remove(0);
    let tools = setup
        .host
        .mcp_tools()
        .into_iter()
        .map(|t| format!("{}/{}", t.server, t.name));
    (connector, tools.collect())
}

fn asked(server: &Fake, path: &str) -> Vec<Request> {
    server.requests().into_iter().filter(|r| r.path == path).collect()
}

#[tokio::test]
async fn the_connected_account_serves_the_connector_read_only_until_the_agent_is_cut_off() {
    let server = with_mcp(28_800).await;
    let setup = host_with_connector(&server);
    assert_eq!(setup.host.github().agent_access().unwrap(), GitHubAgentAccess::ReadOnly);
    assert_eq!(state(&setup).0.status, "disconnected");

    sign_in(&setup).await;
    let (connector, tools) = state(&setup);
    assert_eq!(
        (connector.status, connector.account, connector.unused_key),
        ("connected", true, false)
    );
    assert_eq!(
        tools,
        ["connector-github/list_issues"],
        "the tool that writes is left out"
    );
    let sent = asked(&server, "/mcp");
    assert!(!sent.is_empty());
    assert!(
        sent.iter()
            .all(|r| r.header("authorization") == Some("Bearer ghu_first"))
    );
    assert!(sent.iter().all(|r| r.header("x-mcp-readonly") == Some("true")));
    let shown = serde_json::to_string(&connector).unwrap();
    assert!(!shown.contains("ghu_"), "{shown}");

    // Off: the account stays, nothing runs, nothing is asked.
    setup
        .host
        .github()
        .set_agent_access(GitHubAgentAccess::Off)
        .await
        .unwrap();
    let (connector, tools) = state(&setup);
    assert_eq!((connector.status, connector.account), ("disconnected", true));
    assert!(tools.is_empty() && setup.host.github().account().unwrap().is_some());
    let before = asked(&server, "/mcp").len();
    setup.host.mcp_reload(&CancellationToken::new()).await.unwrap();
    assert!(state(&setup).1.is_empty());
    assert_eq!(asked(&server, "/mcp").len(), before);

    setup
        .host
        .github()
        .set_agent_access(GitHubAgentAccess::ReadOnly)
        .await
        .unwrap();
    assert_eq!(state(&setup).1, ["connector-github/list_issues"]);
    // A start of the program reads it all again.
    setup.host.mcp_reload(&CancellationToken::new()).await.unwrap();
    assert_eq!(state(&setup).1, ["connector-github/list_issues"]);

    setup.host.github().sign_out().await.unwrap();
    let (connector, tools) = state(&setup);
    assert_eq!((connector.status, connector.account), ("disconnected", false));
    assert!(tools.is_empty());
}

#[tokio::test]
async fn the_connector_uses_a_renewed_token_without_a_key_of_its_own() {
    let server = with_mcp(10).await;
    let setup = host_with_connector(&server);
    sign_in(&setup).await;
    assert_eq!(state(&setup).1, ["connector-github/list_issues"]);
    let sent = asked(&server, "/mcp");
    assert!(
        sent.iter()
            .all(|r| r.header("authorization") == Some("Bearer ghu_renewed")),
        "a token about to end is renewed before it is sent"
    );

    let refused = setup
        .host
        .connectors()
        .connect("github", "ghp_typed")
        .await
        .unwrap_err();
    assert!(refused.message().contains("no key is typed"), "{}", refused.message());
}

#[tokio::test]
async fn a_key_typed_before_serves_only_while_no_account_is_connected() {
    let server = with_mcp(28_800).await;
    let setup = host_with_connector(&server);
    setup
        .host
        .mcp()
        .upsert(McpServerConfig::new(
            "connector-github",
            McpTransport::Http {
                url: format!("{}/mcp", server.url),
            },
        ))
        .unwrap();
    let key = [("Authorization".to_owned(), "Bearer ghp_before".to_owned())];
    setup
        .host
        .mcp()
        .set_values("connector-github", &key.into_iter().collect())
        .unwrap();
    setup.host.mcp_reload(&CancellationToken::new()).await.unwrap();
    assert_eq!(state(&setup).1.len(), 2, "as before: every tool the key gives");
    let last = asked(&server, "/mcp").pop().unwrap();
    assert_eq!(last.header("authorization"), Some("Bearer ghp_before"));
    assert_eq!(last.header("x-mcp-readonly"), None);

    sign_in(&setup).await;
    let (connector, tools) = state(&setup);
    assert!(connector.account && connector.unused_key);
    assert_eq!(tools, ["connector-github/list_issues"]);
    let last = asked(&server, "/mcp").pop().unwrap();
    assert_eq!(last.header("authorization"), Some("Bearer ghu_first"));

    // The agent cut off, the old key does not stand in.
    setup
        .host
        .github()
        .set_agent_access(GitHubAgentAccess::Off)
        .await
        .unwrap();
    setup.host.mcp_reload(&CancellationToken::new()).await.unwrap();
    assert!(state(&setup).1.is_empty());

    // Forgetting it changes nothing that runs.
    setup
        .host
        .github()
        .set_agent_access(GitHubAgentAccess::ReadOnly)
        .await
        .unwrap();
    let before = asked(&server, "/mcp").len();
    assert!(setup.host.connectors().disconnect("github").await.unwrap());
    assert_eq!(asked(&server, "/mcp").len(), before);
    let (connector, tools) = state(&setup);
    assert!(!connector.unused_key);
    assert_eq!(tools, ["connector-github/list_issues"]);
    setup.host.github().sign_out().await.unwrap();
    assert!(state(&setup).1.is_empty());
}

#[tokio::test]
async fn connecting_the_account_leaves_the_persons_own_servers_running() {
    let server = with_mcp(28_800).await;
    let setup = host_with_connector(&server);
    setup
        .host
        .mcp()
        .upsert(McpServerConfig::new(
            "mine",
            McpTransport::Http {
                url: format!("{}/mine", server.url),
            },
        ))
        .unwrap();
    setup.host.mcp_reload(&CancellationToken::new()).await.unwrap();
    let started = asked(&server, "/mine").len();

    sign_in(&setup).await;
    setup
        .host
        .github()
        .set_agent_access(GitHubAgentAccess::Off)
        .await
        .unwrap();
    setup.host.github().sign_out().await.unwrap();

    assert_eq!(asked(&server, "/mine").len(), started, "not started again");
    assert!(state(&setup).1.iter().any(|tool| tool.starts_with("mine/")));
    let mine = asked(&server, "/mine");
    assert!(
        mine.iter().all(|r| r.header("authorization").is_none()),
        "no token of the account"
    );
}

// --- 22.2: what the panel reads --------------------------------------------------------------------------------------

/// A project on `o/r` of a connected account, and the questions asked of it.
async fn panel(server: &Fake) -> (Setup, String) {
    let setup = host_for(server);
    with_token(&setup).await;
    let id = project(&setup, "p", &[("origin", "https://github.com/o/r.git")]);
    (setup, id)
}

async fn ask(setup: &Setup, id: &str, what: Value) -> Result<Value, GitHubError> {
    let what: GitHubRead = serde_json::from_value(what).unwrap();
    setup.host.github().read(id, &what, &CancellationToken::new()).await
}

/// The paths the fake was asked after the account was checked.
fn asked_paths(server: &Fake) -> Vec<String> {
    server.requests().into_iter().skip(1).map(|r| r.path).collect()
}

fn row(number: u64, extra: &str) -> String {
    format!(
        r#"{{"number":{number},"title":"t{number}","state":"open","user":{{"login":"u","avatar_url":"a","id":1}},"created_at":"c","updated_at":"d","html_url":"h","labels":[{{"name":"bug","color":"f00","id":2}}],"node_id":"x"{extra}}}"#
    )
}

#[tokio::test]
async fn the_open_pull_requests_are_listed_a_page_at_a_time_with_the_fields_shown() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/pulls?state=open&sort=updated&direction=desc&per_page=30&page=1" => {
            reply(200, format!("[{},{}]", row(2, r#","draft":true"#), row(1, "")))
                .with("link", r#"<https://api.github.com/x?page=2>; rel="next""#)
        }
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let listed = ask(&setup, &id, json!({"what": "pulls"})).await.unwrap();
    assert_eq!(listed["more"], true);
    assert_eq!(listed["page"], 1);
    assert_eq!(
        listed["items"][0],
        json!({"number": 2, "title": "t2", "state": "draft", "draft": true, "user": {"login": "u", "avatar_url": "a"},
               "created_at": "c", "updated_at": "d", "html_url": "h", "labels": [{"name": "bug", "color": "f00"}],
               "comments": null})
    );
    assert_eq!(listed["items"][1]["state"], "open");
}

#[tokio::test]
async fn merged_pull_requests_a_search_and_issues_are_asked_of_githubs_search_within_the_repository() {
    let server = fake(|request, _| match request.path.split('?').next().unwrap() {
        "/user" => reply(200, USER),
        "/search/issues" => reply(
            200,
            format!(
                r#"{{"total_count":31,"items":[{}]}}"#,
                row(3, r#","pull_request":{"merged_at":"m"}"#).replace(r#""state":"open""#, r#""state":"closed""#)
            ),
        ),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let merged = ask(&setup, &id, json!({"what": "pulls", "state": "merged"}))
        .await
        .unwrap();
    assert_eq!(merged["items"][0]["state"], "merged");
    assert_eq!((&merged["more"], &merged["total"]), (&json!(true), &json!(31)));
    assert!(merged["items"][0].get("pull_request").is_none(), "{merged}");
    ask(
        &setup,
        &id,
        json!({"what": "issues", "state": "closed", "search": "label:bug crash", "page": 2}),
    )
    .await
    .unwrap();
    let paths = asked_paths(&server);
    assert_eq!(
        paths[0],
        "/search/issues?q=repo%3Ao%2Fr+is%3Apr+is%3Amerged&sort=updated&order=desc&per_page=30&page=1"
    );
    assert_eq!(
        paths[1],
        "/search/issues?q=label%3Abug+crash+repo%3Ao%2Fr+is%3Aissue+is%3Aclosed&sort=updated&order=desc&per_page=30&page=2"
    );

    // Another repository cannot be added to the search, and an issue is never merged: nothing is asked.
    for what in [
        json!({"what": "issues", "search": "repo:other/secret"}),
        json!({"what": "pulls", "search": "x org:other"}),
        json!({"what": "issues", "state": "merged"}),
    ] {
        let failure = ask(&setup, &id, what).await.unwrap_err();
        assert_eq!(failure.kind(), "invalid", "{failure}");
    }
    assert_eq!(asked_paths(&server).len(), 2);
}

#[tokio::test]
async fn a_pull_request_comes_with_its_comments_reviews_line_comments_files_and_commits() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/pulls/7" => reply(
            200,
            r#"{"number":7,"title":"T","body":"B","state":"closed","merged":true,"created_at":"c","updated_at":"d","head":{"ref":"f","sha":"s","repo":{"private":true}},"base":{"ref":"main","sha":"b"},"additions":4,"html_url":"h","secret_field":"no"}"#,
        ),
        "/repos/o/r/issues/7/comments?per_page=100" => {
            reply(200, r#"[{"id":1,"body":"hello","created_at":"c","html_url":"h"}]"#)
        }
        "/repos/o/r/pulls/7/reviews?per_page=100" => {
            reply(200, r#"[{"id":2,"state":"APPROVED","html_url":"h"}]"#)
        }
        "/repos/o/r/pulls/7/comments?per_page=100" => reply(
            200,
            r#"[{"id":3,"body":"here","created_at":"c","path":"a.rs","line":4,"diff_hunk":"@@","html_url":"h"}]"#,
        ),
        "/repos/o/r/pulls/7/files?per_page=100" => reply(
            200,
            r#"[{"filename":"a.rs","status":"modified","additions":1,"deletions":2,"patch":"@@ -1 +1 @@","raw_url":"no"}]"#,
        ),
        "/repos/o/r/pulls/7/commits?per_page=100" => reply(
            200,
            r#"[{"sha":"s","commit":{"message":"m","author":{"name":"n","email":"e@x","date":"d"}},"author":{"login":"u"},"html_url":"h"}]"#,
        ),
        "/repos/o/r/issues/8" => reply(
            200,
            r#"{"number":8,"title":"I","state":"closed","state_reason":"completed","created_at":"c","updated_at":"d","html_url":"h"}"#,
        ),
        "/repos/o/r/issues/8/comments?per_page=100" => reply(200, "[]"),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let pull = ask(&setup, &id, json!({"what": "pull", "number": 7})).await.unwrap();
    assert_eq!(pull["pull"]["head"], json!({"ref": "f", "sha": "s", "label": null}));
    assert_eq!(pull["pull"]["merged"], true);
    assert!(!pull.to_string().contains("secret_field"), "{pull}");
    assert_eq!(pull["comments"][0]["body"], "hello");
    assert_eq!(pull["reviews"][0]["state"], "APPROVED");
    assert_eq!(pull["line_comments"][0]["line"], 4);
    assert_eq!(pull["truncated"], false);
    let files = ask(&setup, &id, json!({"what": "pull_files", "number": 7}))
        .await
        .unwrap();
    assert_eq!(files["files"][0]["patch"], "@@ -1 +1 @@");
    assert!(files["files"][0].get("raw_url").is_none());
    let commits = ask(&setup, &id, json!({"what": "pull_commits", "number": 7}))
        .await
        .unwrap();
    assert_eq!(commits["commits"][0]["name"], "n");
    assert!(!commits.to_string().contains("e@x"), "no address is shown: {commits}");
    let issue = ask(&setup, &id, json!({"what": "issue", "number": 8})).await.unwrap();
    assert_eq!(issue["issue"]["state_reason"], "completed");
}

#[tokio::test]
async fn folders_and_files_are_read_at_a_ref_and_a_path_stays_a_path() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/contents?ref=feature%2Fx" => reply(
            200,
            r#"[{"name":"b.txt","path":"b.txt","type":"file","size":2,"sha":"1","url":"no"},{"name":"src","path":"src","type":"dir","sha":"2"}]"#,
        ),
        "/repos/o/r/contents/my%20dir/a%3Fb%23c.rs" => reply(200, "fn main() {}\n"),
        "/repos/o/r/contents/bin" => reply(200, "a\u{0}b"),
        "/repos/o/r/contents/big" => reply(200, "x".repeat(1024 * 1024 + 1)),
        "/repos/o/r/git/trees/main?recursive=1" => reply(
            200,
            r#"{"tree":[{"path":"src","type":"tree"},{"path":"src/a.rs","type":"blob"}],"truncated":false}"#,
        ),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let root = ask(&setup, &id, json!({"what": "tree", "at": "feature/x"}))
        .await
        .unwrap();
    let names: Vec<&str> = root["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["src", "b.txt"], "folders first");
    assert!(!root.to_string().contains("url"), "{root}");
    let file = ask(&setup, &id, json!({"what": "file", "path": "my dir/a?b#c.rs"}))
        .await
        .unwrap();
    assert_eq!(file["text"], "fn main() {}\n");
    let asked = server.requests();
    assert_eq!(
        asked.last().unwrap().header("accept"),
        Some("application/vnd.github.raw+json")
    );
    let binary = ask(&setup, &id, json!({"what": "file", "path": "bin"})).await.unwrap();
    assert_eq!((&binary["binary"], binary.get("text")), (&json!(true), None));
    let big = ask(&setup, &id, json!({"what": "file", "path": "big"})).await.unwrap();
    assert_eq!((&big["too_big"], big.get("text")), (&json!(true), None));
    let paths = ask(&setup, &id, json!({"what": "paths", "at": "main"})).await.unwrap();
    assert_eq!(paths["paths"], json!(["src/a.rs"]));

    let before = server.requests().len();
    for what in [
        json!({"what": "file", "path": "../../user"}),
        json!({"what": "file", "path": ""}),
        json!({"what": "tree", "path": "/etc"}),
        json!({"what": "tree", "at": "a b"}),
        json!({"what": "paths", "at": "../x"}),
    ] {
        let failure = ask(&setup, &id, what.clone()).await.unwrap_err();
        assert_eq!(failure.kind(), "invalid", "{what}: {failure}");
    }
    assert_eq!(server.requests().len(), before, "nothing was asked");
}

// --- 22.3: checks, history, actions, releases, and the pull requests followed ----------------------------------------

#[tokio::test]
async fn the_checks_of_a_pull_request_say_what_could_not_be_read() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/pulls/7" => reply(200, r#"{"head":{"sha":"abc"}}"#),
        "/repos/o/r/commits/abc/status?per_page=100" => reply(
            200,
            r#"{"statuses":[{"context":"ci/x","state":"success","target_url":"t"}]}"#,
        ),
        "/repos/o/r/commits/abc/check-runs?per_page=100" => {
            reply(403, r#"{"message":"Resource not accessible by integration"}"#)
        }
        "/repos/o/r/actions/runs?head_sha=abc&per_page=50" => reply(
            200,
            r#"{"workflow_runs":[{"id":9,"name":"build","status":"completed","conclusion":"failure","head_sha":"abc","event":"push","run_number":1,"created_at":"c","updated_at":"u","html_url":"h"}]}"#,
        ),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let read = ask(&setup, &id, json!({"what": "pull_checks", "number": 7}))
        .await
        .unwrap();
    assert_eq!(read["summary"], "failing");
    assert_eq!(read["unread"], json!(["check_runs"]));
    assert_eq!(
        read["checks"][0],
        json!({"name": "ci/x", "state": "passing", "url": "t"})
    );
    assert_eq!(read["checks"][1]["run"], 9);
}

#[tokio::test]
async fn commits_a_comparison_runs_jobs_and_releases_are_read() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/commits?sha=main&per_page=40&page=1&path=src%2Fa.rs" => reply(
            200,
            r#"[{"sha":"s1","commit":{"message":"m","author":{"name":"n","date":"d"}},"html_url":"h"}]"#,
        ),
        "/repos/o/r/commits/s1" => reply(
            200,
            r#"{"sha":"s1","commit":{"message":"m"},"html_url":"h","stats":{"additions":2,"deletions":1,"total":3},"files":[{"filename":"a","status":"added","patch":"p"}]}"#,
        ),
        "/repos/o/r/compare/main...feature%2Fx?per_page=100" => reply(
            200,
            r#"{"status":"ahead","ahead_by":1,"behind_by":0,"total_commits":1,"commits":[{"sha":"s2","commit":{"message":"n"},"html_url":"h"}],"files":[],"html_url":"c"}"#,
        ),
        "/repos/o/r/actions/runs?per_page=30&page=2&branch=main" => {
            reply(200, r#"{"total_count":31,"workflow_runs":[]}"#)
        }
        "/repos/o/r/actions/runs/9/jobs?per_page=100" => reply(
            200,
            r#"{"total_count":1,"jobs":[{"id":5,"name":"test","status":"completed","conclusion":"failure","html_url":"h","steps":[{"number":1,"name":"run","status":"completed","conclusion":"failure"}]}]}"#,
        ),
        "/repos/o/r/releases?per_page=20&page=1" => reply(
            200,
            r#"[{"id":1,"tag_name":"v1","created_at":"c","html_url":"h","assets":[{"name":"a.zip","size":3,"download_count":2,"browser_download_url":"u","url":"no"}]}]"#,
        ),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let commits = ask(
        &setup,
        &id,
        json!({"what": "commits", "at": "main", "path": "src/a.rs"}),
    )
    .await
    .unwrap();
    assert_eq!(
        (&commits["commits"][0]["name"], &commits["more"]),
        (&json!("n"), &json!(false))
    );
    let commit = ask(&setup, &id, json!({"what": "commit", "sha": "s1"})).await.unwrap();
    assert_eq!(commit["stats"], json!({"additions": 2, "deletions": 1}));
    assert_eq!(commit["files"][0]["patch"], "p");
    let compared = ask(
        &setup,
        &id,
        json!({"what": "compare", "base": "main", "head": "feature/x"}),
    )
    .await
    .unwrap();
    assert_eq!(
        (&compared["ahead_by"], &compared["truncated"]),
        (&json!(1), &json!(false))
    );
    let runs = ask(&setup, &id, json!({"what": "runs", "branch": "main", "page": 2}))
        .await
        .unwrap();
    assert_eq!(runs["more"], false);
    let jobs = ask(&setup, &id, json!({"what": "jobs", "run": 9})).await.unwrap();
    assert_eq!(jobs["jobs"][0]["steps"][0]["conclusion"], "failure");
    let releases = ask(&setup, &id, json!({"what": "releases"})).await.unwrap();
    assert!(releases["items"][0]["assets"][0].get("url").is_none(), "{releases}");
}

#[tokio::test]
async fn a_jobs_log_is_fetched_where_github_points_without_the_token() {
    // Another origin, as GitHub's log store is: it must never see the token.
    let store = fake(|_, _| {
        reply(
            200,
            format!(
                "first\n{}2026-11-30T12:00:00.0000000Z ##[error]it broke\nlast\n",
                "x".repeat(300 * 1024) + "\n"
            ),
        )
    })
    .await;
    let away = format!("{}/log?sig=1", store.url);
    let server = fake(move |request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/actions/jobs/5/logs" => reply(302, "").with("location", away.clone()),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let log = ask(&setup, &id, json!({"what": "job_log", "job": 5})).await.unwrap();
    assert_eq!(log["truncated"], true);
    assert_eq!(log["errors"], json!(["it broke"]));
    assert_eq!(log["text"], "##[error]it broke\nlast");
    let asked = store.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].header("authorization"), None, "{}", asked[0].head);
}

#[tokio::test]
async fn the_pull_requests_a_call_opened_are_followed_and_nothing_without_an_account() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/pulls/1" => reply(
            200,
            r#"{"title":"new","html_url":"https://github.com/o/r/pull/1","state":"open","additions":3,"created_at":"2026-11-30T12:00:05Z","updated_at":"u","head":{"sha":"abc"},"mergeable_state":"clean"}"#,
        ),
        "/repos/o/r/pulls/2" => reply(
            200,
            r#"{"title":"old","html_url":"h","state":"closed","merged":true,"created_at":"2020-01-01T00:00:00Z","updated_at":"u","head":{"sha":"def"}}"#,
        ),
        "/repos/o/r/commits/abc/status?per_page=100" => reply(200, r#"{"statuses":[]}"#),
        "/repos/o/r/commits/abc/check-runs?per_page=100" => reply(
            200,
            r#"{"check_runs":[{"name":"t","status":"completed","conclusion":"success"}]}"#,
        ),
        _ => reply(404, r#"{"message":"Not Found"}"#),
    })
    .await;
    let setup = host_for(&server);
    let candidates: Vec<seshat_host::GitHubPullCandidate> = serde_json::from_value(json!([
        {"url": "https://github.com/o/r/pull/1", "started_at": "2026-11-30T12:00:00.000Z", "ended_at": "2026-11-30T12:00:10.000Z"},
        {"url": "https://github.com/o/r/pull/1"},
        {"url": "https://github.com/o/r/pull/2", "started_at": "2026-11-30T12:00:00.000Z"},
        {"url": "https://github.com/o/r/pull/3"},
        {"url": "https://evil.test/o/r/pull/4"},
    ]))
    .unwrap();
    let cancel = CancellationToken::new();
    let none = setup.host.github().track_pulls(&candidates, &cancel).await.unwrap();
    assert_eq!(none, json!({"pulls": [], "credential": "none"}));
    assert!(server.requests().is_empty());
    with_token(&setup).await;
    let tracked = setup.host.github().track_pulls(&candidates, &cancel).await.unwrap();
    assert_eq!(tracked["credential"], "connector");
    assert_eq!(
        tracked["pulls"],
        json!([{"owner": "o", "repo": "r", "number": 1, "title": "new", "url": "https://github.com/o/r/pull/1",
                "state": "open", "additions": 3, "deletions": 0, "checks": "passing", "mergeable_state": "clean",
                "updated_at": "u"}])
    );
    assert!(tracked["note"].is_string(), "the one not found is said: {tracked}");
}

/// A zip archive as GitHub gives one: every file inside one folder of its own.
fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.add_directory("o-r-abc/", options).unwrap();
    for (path, content) in files {
        writer.start_file(format!("o-r-abc/{path}"), options).unwrap();
        std::io::Write::write_all(&mut writer, content).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[tokio::test]
async fn the_lines_of_code_of_a_ref_are_counted_from_its_archive_and_kept_by_commit() {
    let huge = vec![b'a'; 5 * 1024 * 1024 + 1];
    let packed = archive(&[
        ("src/main.rs", b"fn main() {\n    // said\n\n}\n"),
        ("src/web/app.ts", b"one\ntwo"),
        ("README.md", b"a\nb\nc\n"),
        ("Cargo.lock", b"a\n"),
        ("web/app.min.js", b"a\n"),
        ("target/built.rs", b"a\n"),
        ("apps/x/node_modules/y/z.js", b"a\n"),
        ("src/blob.rs", b"a\0b\n"),
        ("src/target.rs", b"a\n"),
        ("src/huge.rs", &huge),
    ]);
    // Another origin, as GitHub's archives are: it must never see the token.
    let store = fake(move |_, _| Reply::bytes(200, packed.clone())).await;
    let away = format!("{}/archive?sig=1", store.url);
    let server = fake(move |request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/commits/feature%2Fx" => reply(200, SHA),
        path if path == format!("/repos/o/r/zipball/{SHA}") => reply(302, "").with("location", away.clone()),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let question = json!({"what": "lines", "at": "feature/x"});
    let counted = ask(&setup, &id, question.clone()).await.unwrap();
    assert_eq!(
        counted,
        json!({"sha": SHA, "lines": 7, "files": 3, "partial": true,
               "languages": [{"name": "Rust", "lines": 5}, {"name": "TypeScript", "lines": 2}]})
    );
    let commit = server
        .requests()
        .into_iter()
        .find(|r| r.path.contains("/commits/"))
        .unwrap();
    assert_eq!(commit.header("accept"), Some("application/vnd.github.sha"));
    let asked = store.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].header("authorization"), None, "{}", asked[0].head);

    // The same commit is not downloaded again.
    assert_eq!(ask(&setup, &id, question).await.unwrap(), counted);
    assert_eq!(store.requests().len(), 1);
}

#[tokio::test]
async fn an_answer_that_names_no_commit_or_no_archive_counts_nothing() {
    let store = fake(|_, _| reply(200, "not a zip")).await;
    let away = format!("{}/archive", store.url);
    let server = fake(move |request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/commits/bad" => reply(200, "../../steal"),
        "/repos/o/r/commits/main" => reply(200, SHA),
        path if path == format!("/repos/o/r/zipball/{SHA}") => reply(302, "").with("location", away.clone()),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    for (at, said) in [
        ("bad", "named no commit"),
        ("main", "could not be read"),
        ("a..b", "not a branch"),
    ] {
        let error = ask(&setup, &id, json!({"what": "lines", "at": at})).await.unwrap_err();
        assert!(error.to_string().contains(said), "{at}: {error}");
    }
    assert!(!server.requests().iter().any(|r| r.path.contains("zipball/..")));
}

#[tokio::test]
async fn a_jobs_annotations_are_read_and_their_absence_said() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/check-runs/5/annotations?per_page=20&page=1" | "/repos/o/r/check-runs/5/annotations?per_page=20" => {
            let long = "x".repeat(1_500);
            reply(
                200,
                format!(
                    r#"[{{"annotation_level":"failure","title":"t","message":"The job was not started","path":".github","blob_href":"h"}},{{"message":"{long}"}}]"#
                ),
            )
        }
        "/repos/o/r/check-runs/6/annotations?per_page=20" => reply(403, r#"{"message":"Resource not accessible"}"#),
        _ => reply(404, r#"{"message":"Not Found"}"#),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let read = ask(&setup, &id, json!({"what": "job_notes", "job": 5})).await.unwrap();
    assert_eq!(read["unread"], false);
    assert_eq!(
        read["notes"][0],
        json!({"level": "failure", "title": "t", "message": "The job was not started"})
    );
    assert_eq!(read["notes"][1]["message"].as_str().unwrap().len(), 1_000);
    for job in [6, 7] {
        let none = ask(&setup, &id, json!({"what": "job_notes", "job": job}))
            .await
            .unwrap();
        assert_eq!(none, json!({"notes": [], "unread": true}), "{job}");
    }
}

#[tokio::test]
async fn a_check_run_of_actions_says_the_run_and_the_job_to_open() {
    let server = fake(|request, _| match request.path.as_str() {
        "/user" => reply(200, USER),
        "/repos/o/r/pulls/7" => reply(200, r#"{"head":{"sha":"abc"}}"#),
        "/repos/o/r/commits/abc/status?per_page=100" => reply(200, r#"{"statuses":[]}"#),
        "/repos/o/r/commits/abc/check-runs?per_page=100" => reply(
            200,
            r#"{"check_runs":[
                {"name":"a","status":"completed","conclusion":"success","html_url":"https://github.com/o/r/actions/runs/12/job/34"},
                {"name":"b","status":"completed","conclusion":"success","html_url":"https://ci.example/5"}]}"#,
        ),
        _ => reply(404, "{}"),
    })
    .await;
    let (setup, id) = panel(&server).await;
    let read = ask(&setup, &id, json!({"what": "pull_checks", "number": 7}))
        .await
        .unwrap();
    let ids: Vec<(&Value, &Value)> = read["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|check| (&check["run"], &check["job"]))
        .collect();
    assert_eq!(ids, [(&json!(12), &json!(34)), (&Value::Null, &Value::Null)]);
}
