#![allow(clippy::unwrap_used, clippy::panic)]
//! The micro-VM place against a fake program: what it asks for, in which order, and what it refuses.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_env_api::{
    EnvBackend, EnvError, EnvOwner, EnvSpec, EnvState, IsolationClass, Level, Mount, NetworkPolicy, Persistence,
    ProtectedPlaces, Resources, Volume,
};
use seshat_env_microvm::{
    LABEL_INSTANCE, MicroVmBackend, MicroVmOptions, VmError, VmFuture, VmSpec, Vmm, VmmInfo, capabilities_of,
    create_args,
};
use seshat_tools_process::process::{ExecFuture, Executor, Outcome, ProcessCommand, ProcessOutput};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Record {
    calls: Vec<String>,
    created: Vec<VmSpec>,
    listed: Vec<String>,
    fail_create: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Record>>);

impl Fake {
    fn record<T>(&self, f: impl FnOnce(&mut Record) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }
    fn call(&self, what: String) {
        self.record(|r| r.calls.push(what));
    }
}

impl Vmm for Fake {
    fn probe(&self) -> VmFuture<'_, VmmInfo> {
        Box::pin(async {
            Ok(VmmInfo {
                version: "msb 0.8".into(),
            })
        })
    }
    fn create<'a>(&'a self, spec: &'a VmSpec) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.call(format!("create {}", spec.name));
            self.record(|r| {
                r.created.push(spec.clone());
                if r.fail_create {
                    Err(VmError("no KVM".into()))
                } else {
                    Ok(())
                }
            })
        })
    }
    fn start<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.call(format!("start {name}"));
            Ok(())
        })
    }
    fn stop<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.call(format!("stop {name}"));
            Ok(())
        })
    }
    fn remove<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()> {
        Box::pin(async move {
            self.call(format!("remove {name}"));
            Ok(())
        })
    }
    fn list_by_label<'a>(&'a self, label: &'a str) -> VmFuture<'a, Vec<String>> {
        Box::pin(async move {
            self.call(format!("list {label}"));
            Ok(self.record(|r| r.listed.clone()))
        })
    }
}

/// Remembers the command lines it was asked to run, and answers as a command that succeeded.
#[derive(Clone, Default)]
struct Clients(Arc<Mutex<Vec<Seen>>>);

/// A command line the fake client was given: program, arguments, time limit.
type Seen = (String, Vec<String>, Duration);

impl Executor for Clients {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, _cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push((
                command.program().to_string_lossy().into_owned(),
                command
                    .arguments()
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect(),
                command.time_limit(),
            ));
            Ok(ProcessOutput::new(
                Outcome::Exited { code: Some(0) },
                "ok".into(),
                String::new(),
            ))
        })
    }
}

fn spec() -> EnvSpec {
    EnvSpec {
        owner: EnvOwner {
            session: "s1".into(),
            role: None,
            team: None,
        },
        profile: Some("untrusted".into()),
        image: Some("alpine".into()),
        workspace: Mount {
            host: PathBuf::from("/srv/project"),
            guest: "/work".into(),
            writable: true,
        },
        mounts: vec![Mount {
            host: PathBuf::from("/srv/data"),
            guest: "/data".into(),
            writable: false,
        }],
        volumes: vec![Volume {
            name: "cache".into(),
            guest: "/cache".into(),
            writable: true,
        }],
        resources: Resources {
            cpu_millis: Some(1500),
            memory_mb: Some(512),
            pids: None,
            disk_mb: None,
        },
        network: NetworkPolicy::Deny,
        persistence: Persistence::Session,
        labels: BTreeMap::new(),
        ttl: None,
    }
}

fn backend(fake: &Fake, clients: &Clients) -> MicroVmBackend {
    let info = Ok(VmmInfo {
        version: "msb 0.8".into(),
    });
    MicroVmBackend::with_capabilities(
        Arc::new(fake.clone()),
        MicroVmOptions::new("host-a"),
        ProtectedPlaces::new(),
        capabilities_of(&info),
    )
    .with_runner(Arc::new(clients.clone()))
}

#[test]
fn the_place_says_what_it_gives_and_what_it_does_not() {
    let caps = capabilities_of(&Ok(VmmInfo {
        version: "msb 0.8".into(),
    }));
    assert_eq!(caps.class, IsolationClass::MicroVm);
    assert!(caps.available.is_ok());
    assert!(caps.volumes && caps.mounts);
    assert_eq!(caps.pids, Level::Unsupported);
    assert!(!caps.snapshot && !caps.pause);
    let none = capabilities_of(&Err("not found".into()));
    assert!(none.available.unwrap_err().contains("no micro-VM program"));
}

#[test]
fn the_machine_is_asked_for_with_its_mounts_limits_labels_and_no_network() {
    let vm = vm_of(&spec());
    let args = create_args(&vm);
    let pair = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    assert!(pair("--cpus", "2"), "1500 millicores round up to two cpus: {args:?}");
    assert!(pair("--memory", "512M"));
    assert!(pair("--mount-dir", "/srv/project:/work"));
    assert!(pair("--mount-dir", "/srv/data:/data:ro"));
    assert!(pair("--mount-named", "seshat-host-a-cache:/cache"));
    assert!(pair("--net-default", "deny"));
    assert!(pair("--security", "restricted"));
    assert!(pair("--label", "seshat.instance=host-a"));
    assert_eq!(
        &args[args.len() - 2..],
        ["--", "alpine"],
        "the image comes last, after `--`"
    );
}

fn vm_of(spec: &EnvSpec) -> VmSpec {
    seshat_env_microvm::vm_spec(spec, "seshat-vm-x", &MicroVmOptions::new("host-a")).unwrap()
}

#[tokio::test]
async fn a_spec_that_cannot_be_a_machine_is_refused_before_anything_is_made() {
    let fake = Fake::default();
    let backend = backend(&fake, &Clients::default());
    let cancel = CancellationToken::new();
    let mut no_image = spec();
    no_image.image = None;
    assert!(matches!(
        backend.create(&no_image, &cancel).await.err(),
        Some(EnvError::InvalidSpec(_))
    ));
    let mut colon = spec();
    colon.mounts[0].host = PathBuf::from("/srv/a:b");
    assert!(matches!(
        backend.create(&colon, &cancel).await.err(),
        Some(EnvError::InvalidSpec(_))
    ));
    let mut processes = spec();
    processes.resources.pids = Some(64);
    assert!(matches!(
        backend.create(&processes, &cancel).await.err(),
        Some(EnvError::Unenforceable { .. })
    ));
    for entry in [
        "*",
        "10.0.0.1",
        "[::1]",
        "a_b.test",
        "*.com",
        "example.com:x",
        "example.com:0",
        "",
    ] {
        let mut hosts = spec();
        hosts.network = NetworkPolicy::AllowHosts(vec![entry.into()]);
        assert!(
            matches!(
                backend.create(&hosts, &cancel).await.err(),
                Some(EnvError::InvalidSpec(_))
            ),
            "{entry:?}"
        );
    }
    assert!(fake.record(|r| r.calls.is_empty()), "nothing reached the program");
}

#[test]
fn a_list_of_hosts_becomes_one_rule_each_on_a_closed_network() {
    let hosts = ["Example.COM", "api.example.com:443", "*.cdn.example.com", "intranet"].map(String::from);
    let rules = seshat_env_microvm::allow_rules(&hosts).unwrap();
    assert_eq!(
        rules,
        [
            "allow@example.com",
            "allow@api.example.com:tcp:443",
            "allow@*.cdn.example.com",
            "allow@domain=intranet"
        ]
    );
    let mut s = spec();
    s.network = NetworkPolicy::AllowHosts(hosts.to_vec());
    let args = create_args(&vm_of(&s));
    let pair = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    assert!(pair("--net-default", "deny"));
    assert!(pair("--net-rule", "allow@api.example.com:tcp:443"));
    assert_eq!(args.iter().filter(|a| *a == "--net-rule").count(), 4);
}

#[tokio::test]
async fn a_machine_is_made_at_the_first_start_booted_again_after_a_stop_and_removed_at_the_end() {
    let fake = Fake::default();
    let backend = backend(&fake, &Clients::default());
    let cancel = CancellationToken::new();
    let env = backend.create(&spec(), &cancel).await.unwrap();
    assert_eq!(env.state(), EnvState::Created);
    assert_eq!(env.enforcement().class, IsolationClass::MicroVm);
    assert!(env.executor().is_err(), "nothing runs before it starts");
    assert!(fake.record(|r| r.calls.is_empty()));
    env.start(&cancel).await.unwrap();
    env.stop().await.unwrap();
    env.start(&cancel).await.unwrap();
    env.delete().await.unwrap();
    let id = env.id().to_owned();
    assert_eq!(
        fake.record(|r| r.calls.clone()),
        [
            format!("create {id}"),
            format!("stop {id}"),
            format!("start {id}"),
            format!("remove {id}")
        ]
    );
    assert_eq!(env.state(), EnvState::Deleted);
}

#[tokio::test]
async fn a_machine_that_cannot_boot_breaks_the_environment_and_is_not_left_behind() {
    let fake = Fake::default();
    fake.record(|r| r.fail_create = true);
    let backend = backend(&fake, &Clients::default());
    let cancel = CancellationToken::new();
    let env = backend.create(&spec(), &cancel).await.unwrap();
    let error = env.start(&cancel).await.unwrap_err();
    assert!(error.to_string().contains("no KVM"), "{error}");
    assert_eq!(env.state(), EnvState::Broken);
    assert!(fake.record(|r| r.calls.iter().any(|c| c.starts_with("remove "))));
}

#[tokio::test]
async fn a_command_runs_as_msb_exec_in_the_guest_path_with_the_limit_given_to_the_program_too() {
    let fake = Fake::default();
    let clients = Clients::default();
    let backend = backend(&fake, &clients);
    let cancel = CancellationToken::new();
    let env = backend.create(&spec(), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    let command = ProcessCommand::new("ls", "/srv/data/sub")
        .arg("-l")
        .env("A", "1")
        .timeout(Duration::from_secs(30));
    let out = env.executor().unwrap().execute(&command, &cancel).await.unwrap();
    assert!(out.success());
    let (program, args, limit) = clients.0.lock().unwrap()[0].clone();
    assert_eq!(program, "msb");
    let pair = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    assert_eq!(args[0], "exec");
    assert!(pair("--workdir", "/data/sub"));
    assert!(pair("--env", "A=1"));
    assert!(pair("--timeout", "30s"));
    assert!(args.contains(&"--no-stdin".to_owned()));
    assert!(
        args.windows(3)
            .any(|w| w[0] == env.id() && w[1] == "--" && w[2] == "ls")
    );
    assert!(
        limit > Duration::from_secs(30),
        "the client outlives the program's own limit"
    );
}

#[tokio::test]
async fn leftovers_of_this_host_are_listed_and_cleaned_but_live_machines_stay() {
    let fake = Fake::default();
    let backend = backend(&fake, &Clients::default());
    let cancel = CancellationToken::new();
    let env = backend.create(&spec(), &cancel).await.unwrap();
    env.start(&cancel).await.unwrap();
    fake.record(|r| r.listed = vec![env.id().to_owned(), "old-1".into()]);
    assert_eq!(backend.leftovers().await.unwrap(), ["old-1"]);
    assert_eq!(backend.clean_leftovers().await.unwrap(), ["old-1"]);
    fake.record(|r| {
        assert!(r.calls.contains(&format!("list {LABEL_INSTANCE}=host-a")));
        assert!(r.calls.contains(&"remove old-1".to_owned()));
        assert!(!r.calls.contains(&format!("remove {}", env.id())));
    });
}
