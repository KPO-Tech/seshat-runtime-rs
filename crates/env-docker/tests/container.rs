#![allow(clippy::unwrap_used, clippy::panic)]
//! The container place against a fake daemon (offline), and against a real Docker when `SESHAT_DOCKER` is set.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bollard::models::ContainerCreateBody;
use seshat_env_api::{
    EnvBackend, EnvError, EnvOwner, EnvSpec, EnvState, IsolationClass, Level, Mount, NetworkPolicy, Persistence,
    ProtectedPlaces, Resources, Volume,
};
use seshat_env_docker::{
    Daemon, DaemonInfo, DockerBackend, DockerError, DockerFuture, DockerOptions, ExecRequest, ExecStatus,
    LABEL_INSTANCE, LABEL_MANAGED, LABEL_SESSION, LABEL_VOLUME, NetworkInfo, NetworkPlan, capabilities_of,
    container_body, guest_path, kill_request,
};
use seshat_tools_process::process::{Outcome, OutputSink, ProcessCommand, Stream};
use tokio_util::sync::CancellationToken;

const IMAGE: &str = "example.test/seshat/box@sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// What a fake daemon was asked, and how its execs behave.
#[derive(Default)]
struct Record {
    created: Vec<(String, ContainerCreateBody)>,
    started: Vec<String>,
    stopped: Vec<String>,
    removed: Vec<String>,
    execs: Vec<(String, ExecRequest)>,
    listed: Vec<String>,
    networks: Vec<(String, std::collections::HashMap<String, String>)>,
    networks_removed: Vec<String>,
    listed_networks: Vec<String>,
    volumes: Vec<(String, std::collections::HashMap<String, String>)>,
    volumes_removed: Vec<String>,
    listed_volumes: Vec<String>,
    gateway: Option<std::net::IpAddr>,
    fail_start: bool,
    hang: bool,
    output: Vec<(Stream, Vec<u8>)>,
    exit_code: i64,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Record>>);

impl Fake {
    fn record<T>(&self, f: impl FnOnce(&mut Record) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }
}

impl Daemon for Fake {
    fn probe(&self) -> DockerFuture<'_, DaemonInfo> {
        Box::pin(async {
            Ok(DaemonInfo {
                server_version: "27".into(),
                os_type: "linux".into(),
                rootless: true,
                security_options: vec!["name=rootless".into()],
            })
        })
    }

    fn create<'a>(&'a self, name: &'a str, body: ContainerCreateBody) -> DockerFuture<'a, String> {
        Box::pin(async move {
            self.record(|r| {
                r.created.push((name.to_owned(), body));
                Ok(format!("c{}", r.created.len()))
            })
        })
    }

    fn start<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.record(|r| {
                if r.fail_start {
                    return Err(DockerError("no such image".into()));
                }
                r.started.push(id.to_owned());
                Ok(())
            })
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.record(|r| r.stopped.push(id.to_owned()));
            Ok(())
        })
    }

    fn remove<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.record(|r| r.removed.push(id.to_owned()));
            Ok(())
        })
    }

    fn list_by_label<'a>(&'a self, _label: &'a str) -> DockerFuture<'a, Vec<String>> {
        Box::pin(async move { Ok(self.record(|r| r.listed.clone())) })
    }

    fn create_network<'a>(
        &'a self,
        name: &'a str,
        labels: std::collections::HashMap<String, String>,
    ) -> DockerFuture<'a, NetworkInfo> {
        Box::pin(async move {
            self.record(|r| {
                r.networks.push((name.to_owned(), labels));
                Ok(NetworkInfo {
                    id: format!("n{}", r.networks.len()),
                    gateway: r.gateway,
                })
            })
        })
    }

    fn network_gateway<'a>(&'a self, _id: &'a str) -> DockerFuture<'a, Option<std::net::IpAddr>> {
        Box::pin(async move { Ok(self.record(|r| r.gateway)) })
    }

    fn remove_network<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.record(|r| r.networks_removed.push(id.to_owned()));
            Ok(())
        })
    }

    fn create_volume<'a>(
        &'a self,
        name: &'a str,
        labels: std::collections::HashMap<String, String>,
    ) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.record(|r| r.volumes.push((name.to_owned(), labels)));
            Ok(())
        })
    }

    fn list_volumes_by_label<'a>(&'a self, _label: &'a str) -> DockerFuture<'a, Vec<String>> {
        Box::pin(async move { Ok(self.record(|r| r.listed_volumes.clone())) })
    }

    fn remove_volume<'a>(&'a self, name: &'a str) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            self.record(|r| r.volumes_removed.push(name.to_owned()));
            Ok(())
        })
    }

    fn list_networks_by_label<'a>(&'a self, _label: &'a str) -> DockerFuture<'a, Vec<String>> {
        Box::pin(async move { Ok(self.record(|r| r.listed_networks.clone())) })
    }

    fn exec_create<'a>(&'a self, id: &'a str, request: ExecRequest) -> DockerFuture<'a, String> {
        Box::pin(async move {
            self.record(|r| {
                r.execs.push((id.to_owned(), request));
                Ok(format!("e{}", r.execs.len()))
            })
        })
    }

    fn exec_run<'a>(
        &'a self,
        exec: &'a str,
        _stdin: Option<Vec<u8>>,
        sink: &'a mut (dyn FnMut(Stream, &[u8]) + Send),
    ) -> DockerFuture<'a, ()> {
        Box::pin(async move {
            let (hang, output) = self.record(|r| (r.hang && exec == "e1", r.output.clone()));
            if hang {
                std::future::pending::<()>().await;
            }
            for (stream, bytes) in output {
                sink(stream, &bytes);
            }
            Ok(())
        })
    }

    fn exec_status<'a>(&'a self, _exec: &'a str) -> DockerFuture<'a, ExecStatus> {
        Box::pin(async move {
            Ok(ExecStatus {
                running: false,
                exit_code: Some(self.record(|r| r.exit_code)),
                pid: Some(4242),
            })
        })
    }
}

fn spec(workspace: &str) -> EnvSpec {
    EnvSpec {
        owner: EnvOwner {
            session: "s1".into(),
            role: None,
            team: None,
        },
        profile: Some("minimal".into()),
        image: Some(IMAGE.into()),
        workspace: Mount {
            host: PathBuf::from(workspace),
            guest: "/work".into(),
            writable: true,
        },
        mounts: Vec::new(),
        volumes: Vec::new(),
        resources: Resources::default(),
        network: NetworkPolicy::Deny,
        persistence: Persistence::Session,
        labels: BTreeMap::new(),
        ttl: None,
    }
}

fn options() -> DockerOptions {
    let mut options = DockerOptions::new("host-a");
    options.user = Some("1000:1000".into());
    options
}

async fn backend(fake: &Fake) -> DockerBackend {
    let daemon: Arc<dyn Daemon> = Arc::new(fake.clone());
    let info = daemon.probe().await.map_err(|e| e.to_string());
    // The fake answers as a Linux daemon whatever the machine the test runs on.
    let capabilities = capabilities_of(&info, true);
    DockerBackend::with_capabilities(daemon, options(), ProtectedPlaces::new(), capabilities)
}

#[test]
fn a_container_is_hardened_whatever_the_profile_says() {
    let body = container_body(&spec("/srv/project"), &options(), None).unwrap();
    let host = body.host_config.unwrap();
    assert_eq!(host.cap_drop, Some(vec!["ALL".to_owned()]));
    assert_eq!(host.cap_add, None, "no capability is added back");
    assert_eq!(host.security_opt, Some(vec!["no-new-privileges:true".to_owned()]));
    assert_eq!(host.privileged, Some(false));
    assert_eq!(host.readonly_rootfs, Some(true));
    assert_eq!(host.network_mode.as_deref(), Some("none"));
    assert_eq!(host.ipc_mode.as_deref(), Some("private"));
    assert_eq!(host.init, Some(true));
    assert_eq!(host.devices, None);
    assert_eq!(host.publish_all_ports, Some(false));
    // Limits exist even when the profile sets none, and no swap lifts the memory limit.
    assert_eq!(host.memory, Some(2048 * 1024 * 1024));
    assert_eq!(host.memory_swap, host.memory);
    assert_eq!(host.pids_limit, Some(512));
    assert!(host.tmpfs.unwrap()["/tmp"].contains("noexec"));
    assert_eq!(body.user.as_deref(), Some("1000:1000"));
    assert_eq!(body.image.as_deref(), Some(IMAGE));
    assert_eq!(body.working_dir.as_deref(), Some("/work"));
    assert_eq!(body.network_disabled, Some(true));
}

#[test]
fn only_the_declared_mounts_are_there_and_never_the_daemons_socket() {
    let mut s = spec("/srv/project");
    s.mounts.push(Mount {
        host: PathBuf::from("/srv/data"),
        guest: "/data".into(),
        writable: false,
    });
    let host = container_body(&s, &options(), None).unwrap().host_config.unwrap();
    assert_eq!(host.binds, None, "mounts are structured, never a `host:guest` string");
    let mounts = host.mounts.unwrap();
    assert_eq!(mounts.len(), 2);
    assert_eq!(mounts[0].source.as_deref(), Some("/srv/project"));
    assert_eq!(mounts[0].read_only, Some(false));
    assert_eq!(mounts[1].target.as_deref(), Some("/data"));
    assert_eq!(mounts[1].read_only, Some(true));
    for mount in &mounts {
        assert_eq!(mount.bind_options.as_ref().unwrap().create_mountpoint, Some(false));
        assert!(!mount.source.as_deref().unwrap().contains("docker.sock"));
    }
}

#[test]
fn limits_of_the_profile_replace_the_defaults_and_labels_name_the_owner() {
    let mut s = spec("/srv/project");
    s.resources = Resources {
        cpu_millis: Some(1500),
        memory_mb: Some(512),
        pids: Some(64),
        disk_mb: None,
    };
    s.labels.insert("team".into(), "t1".into());
    let body = container_body(&s, &options(), None).unwrap();
    let host = body.host_config.unwrap();
    assert_eq!(host.memory, Some(512 * 1024 * 1024));
    assert_eq!(host.pids_limit, Some(64));
    assert_eq!(host.nano_cpus, Some(1_500_000_000));
    let labels = body.labels.unwrap();
    assert_eq!(labels[LABEL_MANAGED], "true");
    assert_eq!(labels[LABEL_SESSION], "s1");
    assert_eq!(labels[LABEL_INSTANCE], "host-a");
    assert_eq!(labels["team"], "t1");
}

#[test]
fn what_cannot_be_hardened_is_refused_not_weakened() {
    let mut open = spec("/srv/project");
    open.network = NetworkPolicy::AllowHosts(vec!["crates.io".into()]);
    assert!(
        matches!(container_body(&open, &options(), None), Err(EnvError::InvalidSpec(_))),
        "a list of hosts needs its network and proxy"
    );
    let mut bare = spec("/srv/project");
    bare.image = None;
    assert!(matches!(
        container_body(&bare, &options(), None),
        Err(EnvError::InvalidSpec(_))
    ));
    let mut inherit = spec("/srv/project");
    inherit.network = NetworkPolicy::Inherit;
    let host = container_body(&inherit, &options(), None).unwrap().host_config.unwrap();
    assert_eq!(host.network_mode.as_deref(), Some("bridge"));
}

#[test]
fn the_capabilities_say_why_the_place_is_unavailable() {
    let linux = |rootless| DaemonInfo {
        os_type: "linux".into(),
        rootless,
        ..DaemonInfo::default()
    };
    let rootless = capabilities_of(&Ok(linux(true)), true);
    assert!(rootless.available.is_ok() && rootless.reasons.is_empty());
    assert_eq!(rootless.class, IsolationClass::Container);
    assert_eq!(rootless.memory, Level::Enforced);
    let rootful = capabilities_of(&Ok(linux(false)), true);
    assert!(rootful.available.is_ok());
    assert!(rootful.reasons[0].contains("as root"));
    assert!(
        capabilities_of(&Ok(linux(true)), false)
            .available
            .unwrap_err()
            .contains("Linux hosts")
    );
    assert!(
        capabilities_of(&Err("no socket".into()), true)
            .available
            .unwrap_err()
            .contains("no socket")
    );
    let windows = DaemonInfo {
        os_type: "windows".into(),
        ..DaemonInfo::default()
    };
    assert!(capabilities_of(&Ok(windows), true).available.is_err());
}

#[test]
fn a_command_starts_where_the_workspace_is_seen_from_inside() {
    let mut s = spec("/srv/project");
    s.mounts.push(Mount {
        host: PathBuf::from("/srv/project/vendor"),
        guest: "/vendor".into(),
        writable: false,
    });
    assert_eq!(guest_path(&s, &PathBuf::from("/srv/project")), "/work");
    assert_eq!(guest_path(&s, &PathBuf::from("/srv/project/src/a")), "/work/src/a");
    assert_eq!(guest_path(&s, &PathBuf::from("/srv/project/vendor/x")), "/vendor/x");
    assert_eq!(guest_path(&s, &PathBuf::from("/elsewhere")), "/work");
}

#[tokio::test]
async fn a_protected_place_and_an_unenforceable_limit_are_refused_before_any_container() {
    let fake = Fake::default();
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let mut socket = spec("/srv/project");
    socket.mounts.push(Mount {
        host: PathBuf::from("/var/run/docker.sock"),
        guest: "/run/docker.sock".into(),
        writable: true,
    });
    assert!(matches!(
        backend.create(&socket, &cancel).await.map(|_| ()),
        Err(EnvError::ProtectedMount { .. })
    ));
    let mut disk = spec("/srv/project");
    disk.resources.disk_mb = Some(100);
    assert!(matches!(
        backend.create(&disk, &cancel).await.map(|_| ()),
        Err(EnvError::Unenforceable { .. })
    ));
    assert!(fake.record(|r| r.created.is_empty()));
}

#[tokio::test]
async fn an_environment_makes_its_container_at_the_first_start_and_removes_it_at_the_end() {
    let fake = Fake::default();
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&spec("/srv/project"), &cancel).await.unwrap();
    assert_eq!(env.state(), EnvState::Created);
    assert_eq!(env.enforcement().class, IsolationClass::Container);
    assert!(env.executor().is_err(), "nothing runs before it starts");
    assert!(
        fake.record(|r| r.created.is_empty()),
        "nothing is made before it starts"
    );

    env.start(&cancel).await.unwrap();
    assert_eq!(env.state(), EnvState::Running);
    assert!(env.executor().is_ok());
    env.stop().await.unwrap();
    assert!(env.executor().is_err());
    env.start(&cancel).await.unwrap();
    // The same container comes back: its files stayed.
    fake.record(|r| {
        assert_eq!(r.created.len(), 1);
        assert_eq!(r.started, ["c1", "c1"]);
        assert_eq!(r.stopped, ["c1"]);
        assert!(r.created[0].0.starts_with("seshat-host-a-s1-"));
    });
    env.delete().await.unwrap();
    assert_eq!(env.state(), EnvState::Deleted);
    assert_eq!(fake.record(|r| r.removed.clone()), ["c1"]);
}

#[tokio::test]
async fn a_container_that_cannot_start_is_not_left_behind() {
    let fake = Fake::default();
    fake.record(|r| r.fail_start = true);
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&spec("/srv/project"), &cancel).await.unwrap();
    let error = env.start(&cancel).await.unwrap_err();
    assert!(error.to_string().contains("no such image"), "{error}");
    assert_eq!(env.state(), EnvState::Broken);
    assert_eq!(fake.record(|r| r.removed.clone()), ["c1"]);
}

#[tokio::test]
async fn a_command_runs_as_an_exec_and_its_output_reaches_the_sink_and_the_result() {
    let fake = Fake::default();
    fake.record(|r| {
        r.output = vec![
            (Stream::Stdout, b"hello\n".to_vec()),
            (Stream::Stderr, b"warn\n".to_vec()),
        ];
        r.exit_code = 3;
    });
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&spec("/srv/project"), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let command = ProcessCommand::new("ls", "/srv/project/src")
        .arg("-l")
        .env("LANG", "C")
        .inherit_env(["PATH"])
        .stdin("input")
        .on_output(OutputSink::new(move |stream, bytes| {
            log.lock().unwrap().push((stream, bytes.to_vec()));
        }));
    let output = env.executor().unwrap().execute(&command, &cancel).await.unwrap();
    assert_eq!(output.outcome, Outcome::Exited { code: Some(3) });
    assert_eq!(output.stdout, "hello\n");
    assert_eq!(output.stderr, "warn\n");
    assert_eq!(seen.lock().unwrap().len(), 2, "the sink sees every piece");
    fake.record(|r| {
        let (container, request) = &r.execs[0];
        assert_eq!(container, "c1");
        assert_eq!(request.cmd, ["ls", "-l"]);
        assert_eq!(request.working_dir.as_deref(), Some("/work/src"));
        assert_eq!(request.user.as_deref(), Some("1000:1000"));
        assert!(request.stdin);
        assert!(request.env.contains(&"LANG=C".to_owned()));
        assert!(request.env.contains(&"HOME=/tmp".to_owned()));
        // The host's own variables mean nothing inside: `PATH` of the host is not handed over.
        assert!(!request.env.iter().any(|e| e.starts_with("PATH=")));
    });
}

#[tokio::test]
async fn a_command_that_runs_too_long_is_killed_inside_by_its_marker() {
    let fake = Fake::default();
    fake.record(|r| r.hang = true);
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&spec("/srv/project"), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    let command = ProcessCommand::new("sleep", "/srv/project")
        .arg("1000")
        .timeout(Duration::from_millis(50));
    let output = env.executor().unwrap().execute(&command, &cancel).await.unwrap();
    assert_eq!(output.outcome, Outcome::TimedOut);
    fake.record(|r| {
        assert_eq!(r.execs.len(), 2, "the command, then its killing");
        let marker = r.execs[0]
            .1
            .env
            .iter()
            .find(|e| e.starts_with("SESHAT_EXEC="))
            .unwrap()
            .clone();
        let kill = &r.execs[1].1;
        assert_eq!(kill.cmd[0], "sh");
        assert!(
            kill.cmd[2].contains(&marker),
            "the kill finds the run by its own marker"
        );
        assert!(r.stopped.is_empty(), "the container stays when the kill worked");
    });
}

#[tokio::test]
async fn a_cancelled_command_is_an_error_and_is_killed_too() {
    let fake = Fake::default();
    fake.record(|r| r.hang = true);
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&spec("/srv/project"), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    let executor = env.executor().unwrap();
    let command = ProcessCommand::new("sleep", "/srv/project").arg("1000");
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        stop.cancel();
    });
    let error = executor.execute(&command, &cancel).await.unwrap_err();
    assert_eq!(error.kind(), seshat_core_types::ErrorKind::Cancelled);
    assert_eq!(fake.record(|r| r.execs.len()), 2);
}

#[tokio::test]
async fn leftovers_of_this_host_are_removed_and_live_containers_stay() {
    let fake = Fake::default();
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&spec("/srv/project"), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    fake.record(|r| r.listed = vec!["c1".into(), "old-1".into(), "old-2".into()]);
    // Listing shows what would go and removes nothing.
    assert_eq!(backend.leftovers().await.unwrap(), ["old-1", "old-2"]);
    assert!(fake.record(|r| r.removed.is_empty()));
    let removed = backend.clean_leftovers().await.unwrap();
    assert_eq!(removed, ["old-1", "old-2"]);
    assert_eq!(fake.record(|r| r.removed.clone()), ["old-1", "old-2"]);
}

fn with_volume() -> EnvSpec {
    let mut s = spec("/srv/project");
    s.volumes.push(Volume {
        name: "cache".into(),
        guest: "/cache".into(),
        writable: true,
    });
    s.volumes.push(Volume {
        name: "models".into(),
        guest: "/models".into(),
        writable: false,
    });
    s
}

#[test]
fn a_named_volume_is_a_volume_mount_named_after_the_host_and_never_a_bind() {
    let host = container_body(&with_volume(), &options(), None)
        .unwrap()
        .host_config
        .unwrap();
    let mounts = host.mounts.unwrap();
    assert_eq!(mounts.len(), 3, "the workspace and the two volumes");
    assert_eq!(mounts[1].typ, Some(bollard::models::MountType::VOLUME));
    assert_eq!(mounts[1].source.as_deref(), Some("seshat-host-a-cache"));
    assert_eq!(mounts[1].target.as_deref(), Some("/cache"));
    assert_eq!(mounts[1].read_only, Some(false));
    assert_eq!(mounts[2].source.as_deref(), Some("seshat-host-a-models"));
    assert_eq!(mounts[2].read_only, Some(true));
    for volume in &mounts[1..] {
        assert!(volume.bind_options.is_none());
        assert_eq!(volume.volume_options.as_ref().unwrap().no_copy, Some(true));
    }
}

#[tokio::test]
async fn volumes_are_made_before_the_container_and_stay_when_the_environment_goes() {
    let fake = Fake::default();
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&with_volume(), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    fake.record(|r| {
        assert_eq!(r.volumes.len(), 2);
        assert_eq!(r.volumes[0].0, "seshat-host-a-cache");
        let labels = &r.volumes[0].1;
        assert_eq!(labels[LABEL_MANAGED], "true");
        assert_eq!(labels[LABEL_INSTANCE], "host-a");
        assert_eq!(labels[LABEL_VOLUME], "cache");
        assert!(!labels.contains_key(LABEL_SESSION), "a volume belongs to no session");
    });
    env.delete().await.unwrap();
    // Neither the end of the environment nor the cleaning of leftovers touches a volume.
    fake.record(|r| r.listed_volumes = vec!["seshat-host-a-cache".into(), "seshat-host-a-models".into()]);
    backend.clean_leftovers().await.unwrap();
    assert!(fake.record(|r| r.volumes_removed.is_empty()));
    assert_eq!(backend.volumes().await.unwrap(), ["cache", "models"]);
    backend.remove_volume("cache").await.unwrap();
    assert_eq!(fake.record(|r| r.volumes_removed.clone()), ["seshat-host-a-cache"]);
    assert!(backend.remove_volume("../etc").await.is_err());
}

fn with_hosts(hosts: &[&str]) -> EnvSpec {
    let mut s = spec("/srv/project");
    s.network = NetworkPolicy::AllowHosts(hosts.iter().map(|h| (*h).to_owned()).collect());
    s
}

#[test]
fn a_list_of_hosts_puts_the_container_on_its_internal_network_with_the_proxy_as_its_only_way_out() {
    let plan = NetworkPlan {
        name: "seshat-net".into(),
        proxy: "172.30.0.1:3128".parse().unwrap(),
    };
    let body = container_body(&with_hosts(&["crates.io"]), &options(), Some(&plan)).unwrap();
    assert_eq!(body.host_config.unwrap().network_mode.as_deref(), Some("seshat-net"));
    assert_eq!(body.network_disabled, Some(false));
    let env = body.env.unwrap();
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        assert!(env.contains(&format!("{name}=http://172.30.0.1:3128")), "{name}");
    }
    assert!(env.iter().any(|e| e.starts_with("NO_PROXY=")));
}

#[test]
fn only_a_linux_host_can_apply_a_list_of_hosts() {
    let info = DaemonInfo {
        os_type: "linux".into(),
        rootless: true,
        ..DaemonInfo::default()
    };
    assert_eq!(
        capabilities_of(&Ok(info.clone()), true).network,
        seshat_env_api::NetworkSupport::AllowList
    );
    assert_eq!(
        capabilities_of(&Ok(info), false).network,
        seshat_env_api::NetworkSupport::OnOff
    );
}

#[tokio::test]
async fn a_list_of_hosts_makes_a_network_and_a_proxy_and_both_go_with_the_environment() {
    let fake = Fake::default();
    fake.record(|r| r.gateway = Some("127.0.0.1".parse().unwrap()));
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&with_hosts(&["crates.io"]), &cancel).await.unwrap();
    assert_eq!(env.enforcement().network, Level::Enforced);
    env.start(&cancel).await.unwrap();
    assert_eq!(env.state(), EnvState::Running);
    fake.record(|r| {
        assert_eq!(r.networks.len(), 1);
        assert_eq!(
            r.networks[0].1[LABEL_INSTANCE], "host-a",
            "networks are labelled, so leftovers are found"
        );
        let host = r.created[0].1.host_config.as_ref().unwrap();
        assert_eq!(host.network_mode.as_deref(), Some("n1"));
        let proxy = r.created[0]
            .1
            .env
            .as_ref()
            .unwrap()
            .iter()
            .find(|e| e.starts_with("HTTP_PROXY="))
            .unwrap()
            .clone();
        assert!(proxy.starts_with("HTTP_PROXY=http://127.0.0.1:"), "{proxy}");
    });
    // A stop and a start keep the same network and the same proxy address, which the container was given.
    let before = fake.record(|r| r.created[0].1.env.clone());
    env.stop().await.unwrap();
    env.start(&cancel).await.unwrap();
    assert_eq!(fake.record(|r| r.networks.len()), 1);
    assert_eq!(fake.record(|r| r.created.len()), 1);
    assert!(before.is_some());
    env.delete().await.unwrap();
    assert_eq!(fake.record(|r| r.networks_removed.clone()), ["n1"]);
}

#[tokio::test]
async fn with_no_gateway_to_listen_on_nothing_starts_and_nothing_is_left() {
    let fake = Fake::default();
    // No gateway at all: there is nowhere for the proxy to be.
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&with_hosts(&["crates.io"]), &cancel).await.unwrap();
    let error = env.start(&cancel).await.unwrap_err();
    assert!(error.to_string().contains("gateway"), "{error}");
    assert_eq!(env.state(), EnvState::Broken);
    fake.record(|r| {
        assert!(r.created.is_empty(), "no container was made on an open network");
        assert_eq!(r.networks_removed, ["n1"]);
    });
}

#[tokio::test]
async fn a_proxy_that_cannot_listen_stops_the_start_instead_of_opening_the_network() {
    let fake = Fake::default();
    // An address that is not this machine's: binding fails.
    fake.record(|r| r.gateway = Some("192.0.2.77".parse().unwrap()));
    let backend = backend(&fake).await;
    let cancel = CancellationToken::new();
    let env = backend.create(&with_hosts(&["crates.io"]), &cancel).await.unwrap();
    let error = env.start(&cancel).await.unwrap_err();
    assert!(error.to_string().contains("proxy"), "{error}");
    assert_eq!(env.state(), EnvState::Broken);
    fake.record(|r| {
        assert!(r.created.is_empty() && r.started.is_empty());
        assert_eq!(r.networks_removed, ["n1"]);
    });
}

#[tokio::test]
async fn leftover_networks_of_this_host_are_removed_too() {
    let fake = Fake::default();
    fake.record(|r| r.listed_networks = vec!["old-net".into()]);
    let backend = backend(&fake).await;
    let removed = backend.clean_leftovers().await.unwrap();
    assert_eq!(removed, ["old-net"]);
    assert_eq!(fake.record(|r| r.networks_removed.clone()), ["old-net"]);
}

#[test]
fn the_kill_script_names_nothing_but_its_marker() {
    let request = kill_request("m-1");
    assert_eq!(request.cmd[..2], ["sh", "-c"]);
    assert!(request.cmd[2].contains("SESHAT_EXEC=m-1$"));
    assert!(!request.stdin);
}

/// The tests below need a Docker daemon and an image with `sh`, `cat`, `grep`, `wget` and `tail`; they run only when
/// `SESHAT_DOCKER` is set (`SESHAT_DOCKER_IMAGE` names the image, `alpine:3` by default).
mod real {
    use super::*;
    use seshat_env_docker::BollardDaemon;

    fn wanted() -> bool {
        std::env::var_os("SESHAT_DOCKER").is_some()
    }

    fn image() -> String {
        std::env::var("SESHAT_DOCKER_IMAGE").unwrap_or_else(|_| "alpine:3".to_owned())
    }

    async fn run(
        env: &Arc<dyn seshat_env_api::Environment>,
        script: &str,
        dir: &std::path::Path,
    ) -> (Option<i32>, String) {
        let command = ProcessCommand::new("sh", dir)
            .arg("-c")
            .arg(script)
            .timeout(Duration::from_secs(20));
        let out = env
            .executor()
            .unwrap()
            .execute(&command, &CancellationToken::new())
            .await
            .unwrap();
        let Outcome::Exited { code } = out.outcome else {
            panic!("timed out: {}", out.stdout)
        };
        (code, format!("{}{}", out.stdout, out.stderr))
    }

    #[tokio::test]
    async fn a_real_container_confines_what_runs_inside() {
        if !wanted() {
            eprintln!("SESHAT_DOCKER is not set: the real-daemon tests are skipped");
            return;
        }
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "host secret").unwrap();
        std::fs::write(workspace.path().join("inside.txt"), "seen").unwrap();

        let daemon: Arc<dyn Daemon> = Arc::new(BollardDaemon::connect().unwrap());
        // The capabilities are read from the daemon, but the host's own system is not asked: this test also runs from a
        // machine that is not Linux, against a daemon of Linux containers (Docker Desktop).
        let probe = daemon.probe().await.map_err(|error| error.to_string());
        let capabilities = capabilities_of(&probe, true);
        assert!(capabilities.available.is_ok(), "{:?}", capabilities.available);
        let backend = DockerBackend::with_capabilities(
            Arc::clone(&daemon),
            DockerOptions::new("seshat-e5-test"),
            ProtectedPlaces::new(),
            capabilities,
        );
        backend.clean_leftovers().await.unwrap();

        let mut s = spec(&workspace.path().to_string_lossy());
        s.image = Some(image());
        let cancel = CancellationToken::new();
        let env = backend.create(&s, &cancel).await.unwrap();
        let started = std::time::Instant::now();
        env.start(&cancel).await.unwrap();
        eprintln!(
            "E5 start time (create and start, image present): {:?}",
            started.elapsed()
        );

        let dir = workspace.path();
        assert_eq!(run(&env, "cat inside.txt", dir).await, (Some(0), "seen".to_owned()));
        let secret = outside.path().join("secret.txt");
        let (code, _) = run(&env, &format!("cat {}", secret.display()), dir).await;
        assert_ne!(code, Some(0), "a file outside the mount is not there");
        // No privilege to gain, no capability, a read-only root.
        let (_, status) = run(&env, "grep -E 'NoNewPrivs|CapEff' /proc/self/status", dir).await;
        assert!(status.contains("NoNewPrivs:\t1"), "{status}");
        assert!(status.contains("CapEff:\t0000000000000000"), "{status}");
        let (code, _) = run(&env, "touch /etc/seshat-write-test", dir).await;
        assert_ne!(code, Some(0), "the root is read only");
        // The network is closed: neither a public address nor the cloud metadata address answers.
        let (code, _) = run(&env, "wget -T 3 -q -O- http://169.254.169.254/ ", dir).await;
        assert_ne!(code, Some(0));
        let (code, _) = run(&env, "wget -T 3 -q -O- http://1.1.1.1/ ", dir).await;
        assert_ne!(code, Some(0));
        // The daemon's socket is not inside.
        let (code, _) = run(&env, "test -e /var/run/docker.sock", dir).await;
        assert_ne!(code, Some(0));

        // A command that runs too long is killed inside, and nothing of it is left running.
        let slow = ProcessCommand::new("sh", dir)
            .arg("-c")
            .arg("sleep 31 & sleep 32")
            .timeout(Duration::from_secs(1));
        let out = env.executor().unwrap().execute(&slow, &cancel).await.unwrap();
        assert_eq!(out.outcome, Outcome::TimedOut);
        let (_, left) = run(&env, "ps | grep -c '[s]leep 3[12]'; true", dir).await;
        assert_eq!(left.trim(), "0", "the run and its children are gone");

        env.delete().await.unwrap();
        assert!(backend.clean_leftovers().await.unwrap().is_empty());
    }

    /// The proxy against a real client in a real container. Only the proxy is tried here: the internal network that makes
    /// it the *only* way out needs the host to listen on the network's gateway, which a Linux host does, and Docker
    /// Desktop on another system does not. So the container is on the default network and told to use the proxy.
    #[tokio::test]
    async fn a_real_client_goes_through_the_proxy_and_only_where_the_list_says() {
        if !wanted() {
            eprintln!("SESHAT_DOCKER is not set: the real-daemon tests are skipped");
            return;
        }
        let hosts = vec!["example.com".to_owned(), "169.254.169.254".to_owned()];
        let proxy = seshat_env_docker::Proxy::start(
            std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
            seshat_env_docker::ProxyConfig::allowing(&hosts),
        )
        .await
        .unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let daemon: Arc<dyn Daemon> = Arc::new(BollardDaemon::connect().unwrap());
        let probe = daemon.probe().await.map_err(|error| error.to_string());
        let backend = DockerBackend::with_capabilities(
            Arc::clone(&daemon),
            DockerOptions::new("seshat-e5-net-test"),
            ProtectedPlaces::new(),
            capabilities_of(&probe, true),
        );
        let mut s = spec(&workspace.path().to_string_lossy());
        s.image = Some(image());
        s.owner.session = "net".to_owned();
        s.network = NetworkPolicy::Inherit;
        let cancel = CancellationToken::new();
        let env = backend.create(&s, &cancel).await.unwrap();
        env.start(&cancel).await.unwrap();
        let via = format!("http://host.docker.internal:{}", proxy.addr().port());
        let dir = workspace.path();
        let run_with_proxy = |script: String| {
            let env = Arc::clone(&env);
            let (via, dir) = (via.clone(), dir.to_path_buf());
            async move {
                let command = ProcessCommand::new("sh", &dir)
                    .arg("-c")
                    .arg(script)
                    .env("http_proxy", &via)
                    .env("https_proxy", &via)
                    .timeout(Duration::from_secs(30));
                let out = env
                    .executor()
                    .unwrap()
                    .execute(&command, &CancellationToken::new())
                    .await
                    .unwrap();
                let Outcome::Exited { code } = out.outcome else {
                    panic!("timed out")
                };
                (code, format!("{}{}", out.stdout, out.stderr))
            }
        };
        let (code, text) = run_with_proxy("wget -T 15 -q -O- http://example.com/ | head -c 200".into()).await;
        assert_eq!(code, Some(0), "{text}");
        assert!(text.to_lowercase().contains("example domain"), "{text}");
        let (code, text) = run_with_proxy("wget -T 15 -q -O- https://example.com/ | head -c 200".into()).await;
        assert_eq!(code, Some(0), "https goes through CONNECT: {text}");
        let (code, _) = run_with_proxy("wget -T 10 -q -O- http://www.iana.org/".into()).await;
        assert_ne!(code, Some(0), "a host that is not on the list is refused");
        let (code, _) = run_with_proxy("wget -T 10 -q -O- http://169.254.169.254/latest/meta-data/".into()).await;
        assert_ne!(
            code,
            Some(0),
            "the metadata address is refused even though the list names it"
        );
        let denied = proxy.denied();
        assert!(
            denied.iter().any(|line| line.starts_with("www.iana.org:80")),
            "{denied:?}"
        );
        assert!(
            denied
                .iter()
                .any(|line| line.contains("169.254.169.254") && line.contains("local address")),
            "{denied:?}"
        );
        env.delete().await.unwrap();
    }
}
