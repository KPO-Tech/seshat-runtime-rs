#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stderr)]
//! The micro-VM place against a real `msb`. Skipped unless `SESHAT_MSB` names the program; `SESHAT_MSB_HOME` keeps its state
//! out of the person's own folder. Needs the image `alpine` (pulled at the first run) and a machine that can boot a VM.
//!
//! On Windows, run the built test program itself, not `cargo test`: Cargo puts what it runs in a job that no child may leave,
//! and `msb create` starts its machine outside the job of its caller, so under Cargo it fails with "Access is denied".
//! A second test downloads the pinned release for real, only when `SESHAT_MSB_INSTALL` is set.

use std::sync::Arc;
use std::time::Duration;

use seshat_env_api::{
    EnvBackend, EnvOwner, EnvSpec, EnvState, IsolationClass, Mount, NetworkPolicy, Persistence, ProtectedPlaces,
    Resources,
};
use seshat_env_microvm::{MicroVmBackend, MicroVmOptions, MsbCli};
use seshat_tools_process::process::{Outcome, ProcessCommand};
use tokio_util::sync::CancellationToken;

fn spec(session: &str, workspace: &std::path::Path, network: NetworkPolicy) -> EnvSpec {
    EnvSpec {
        owner: EnvOwner {
            session: session.into(),
            role: None,
            team: None,
        },
        profile: None,
        image: Some("alpine".into()),
        workspace: Mount {
            host: workspace.to_path_buf(),
            guest: "/work".into(),
            writable: true,
        },
        mounts: Vec::new(),
        volumes: Vec::new(),
        resources: Resources {
            cpu_millis: Some(1000),
            memory_mb: Some(256),
            pids: None,
            disk_mb: None,
        },
        network,
        persistence: Persistence::Session,
        labels: std::collections::BTreeMap::new(),
        ttl: None,
    }
}

/// The place over the real program named by `SESHAT_MSB`, or `None` (the test is skipped) when it is not set. Each test has
/// an instance of its own (`tag`): another test's live machine is not a leftover of this one.
async fn connect(tag: &str) -> Option<MicroVmBackend> {
    let Some(program) = std::env::var_os("SESHAT_MSB") else {
        eprintln!("skipped: SESHAT_MSB is not set");
        return None;
    };
    let home = std::env::var_os("SESHAT_MSB_HOME");
    let mut options = MicroVmOptions::new(format!("test-{}-{tag}", std::process::id()));
    options.program = program.clone();
    options.home.clone_from(&home);
    let mut cli = MsbCli::new(program);
    if let Some(home) = &home {
        cli = cli.with_home(home.clone());
    }
    let backend = MicroVmBackend::probe(Arc::new(cli), options, ProtectedPlaces::new()).await;
    let caps = backend.capabilities();
    assert!(caps.available.is_ok(), "{:?}", caps.available);
    Some(backend)
}

#[tokio::test]
async fn a_real_micro_vm_runs_commands_shares_the_workspace_and_closes_the_network() {
    let Some(backend) = connect("run").await else {
        return;
    };
    let workspace = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let env = backend
        .create(&spec("closed", workspace.path(), NetworkPolicy::Deny), &cancel)
        .await
        .unwrap();
    env.start(&cancel).await.unwrap();
    assert_eq!(env.state(), EnvState::Running);
    assert_eq!(env.enforcement().class, IsolationClass::MicroVm);
    let executor = env.executor().unwrap();

    // Its own kernel, the workspace shared both ways, the environment and the exit code carried.
    let run = |script: &'static str| {
        ProcessCommand::new("sh", workspace.path())
            .arg("-c")
            .arg(script)
            .env("A", "1")
            .timeout(Duration::from_secs(30))
    };
    let out = executor
        .execute(&run("uname -s; echo $A > a.txt; cat a.txt; exit 3"), &cancel)
        .await
        .unwrap();
    assert_eq!(out.outcome, Outcome::Exited { code: Some(3) });
    assert!(out.stdout.contains("Linux") && out.stdout.contains('1'), "{out:?}");
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("a.txt")).unwrap().trim(),
        "1"
    );

    // The network is closed: nothing resolves and nothing connects.
    let out = executor
        .execute(
            &run("wget -q -T 5 -O- http://example.com >/dev/null 2>&1; echo net=$?"),
            &cancel,
        )
        .await
        .unwrap();
    assert!(out.stdout.contains("net=1"), "{out:?}");

    // A command that runs past its limit is a timeout, not an exit code.
    let slow = ProcessCommand::new("sleep", workspace.path())
        .arg("30")
        .timeout(Duration::from_secs(3));
    let out = executor.execute(&slow, &cancel).await.unwrap();
    assert_eq!(out.outcome, Outcome::TimedOut, "{out:?}");

    // Stopped and started again, the machine's own files are still there.
    env.stop().await.unwrap();
    assert!(env.executor().is_err());
    env.start(&cancel).await.unwrap();
    env.delete().await.unwrap();
    assert!(backend.leftovers().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_pinned_release_is_downloaded_checked_and_installed() {
    if std::env::var_os("SESHAT_MSB_INSTALL").is_none() {
        eprintln!("skipped: SESHAT_MSB_INSTALL is not set");
        return;
    }
    let policy = Arc::new(seshat_core_egress::EgressPolicy::allow_all());
    let client = seshat_core_egress::EgressClient::new(policy, Duration::from_secs(30)).unwrap();
    let downloader = seshat_model_download::Downloader::new(client);
    let dir = tempfile::tempdir().unwrap();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let program = seshat_env_microvm::install::install(dir.path(), &downloader, os, arch)
        .await
        .unwrap();
    assert_eq!(
        seshat_env_microvm::install::installed(dir.path(), os, arch),
        Some(program.clone())
    );
    let out = std::process::Command::new(&program).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("0.8.4"));
}

#[tokio::test]
async fn a_real_list_of_hosts_lets_only_those_hosts_through() {
    let Some(backend) = connect("hosts").await else {
        return;
    };
    let workspace = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let hosts = NetworkPolicy::AllowHosts(vec!["example.com".into(), "*.iana.org".into()]);
    let env = backend
        .create(&spec("listed", workspace.path(), hosts), &cancel)
        .await
        .unwrap();
    env.start(&cancel).await.unwrap();
    let probe = ProcessCommand::new("sh", workspace.path())
        .arg("-c")
        .arg("for h in example.com www.iana.org iana.org www.rust-lang.org; do wget -q -T 8 -O /dev/null http://$h && echo $h=ok || echo $h=no; done")
        .timeout(Duration::from_secs(90));
    let out = env.executor().unwrap().execute(&probe, &cancel).await.unwrap();
    env.delete().await.unwrap();
    for (host, allowed) in [
        ("example.com", true),
        ("www.iana.org", true),
        ("iana.org", false),
        ("www.rust-lang.org", false),
    ] {
        let line = format!("{host}={}", if allowed { "ok" } else { "no" });
        assert!(out.stdout.lines().any(|l| l.trim() == line), "{line} in {out:?}");
    }
}
