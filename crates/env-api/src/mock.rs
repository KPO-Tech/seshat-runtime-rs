//! A place made for tests: nothing runs, every command is recorded and answers with a success.
//!
//! It follows the rules of a real place: it refuses a specification its capabilities cannot be, keeps the state machine, and
//! hands out an executor only while running. Tests of the host use it to see which environment a session was given.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use seshat_tools_process::process::{ExecFuture, Executor, Outcome, ProcessCommand, ProcessOutput};
use tokio_util::sync::CancellationToken;

use crate::backend::{EnvBackend, EnvFuture, Environment};
use crate::class::{BackendKind, Capabilities, Enforcement, IsolationClass, Level, NetworkSupport};
use crate::error::{EnvError, Result};
use crate::mount::ProtectedPlaces;
use crate::spec::{EnvSpec, NetworkPolicy};
use crate::state::EnvState;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An executor that records what it was asked to run.
#[derive(Clone, Debug, Default)]
pub struct RecordingExecutor {
    ran: Arc<Mutex<Vec<String>>>,
}

impl RecordingExecutor {
    /// The programs run so far, in order, each with its working folder: `program @ folder`.
    #[must_use]
    pub fn ran(&self) -> Vec<String> {
        locked(&self.ran).clone()
    }
}

impl Executor for RecordingExecutor {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, _cancel: &'a CancellationToken) -> ExecFuture<'a> {
        locked(&self.ran).push(format!(
            "{} @ {}",
            command.program().to_string_lossy(),
            command.working_dir().display()
        ));
        Box::pin(async {
            Ok(ProcessOutput::new(
                Outcome::Exited { code: Some(0) },
                String::new(),
                String::new(),
            ))
        })
    }
}

/// The mock kind of place.
#[derive(Clone, Debug)]
pub struct MockBackend {
    kind: BackendKind,
    capabilities: Capabilities,
    protected: ProtectedPlaces,
    next: Arc<AtomicU64>,
}

impl MockBackend {
    /// A mock with these capabilities (see [`MockBackend::container`] for a ready one).
    #[must_use]
    pub fn new(capabilities: Capabilities) -> Self {
        Self {
            kind: BackendKind::Mock,
            capabilities,
            protected: ProtectedPlaces::new(),
            next: Arc::new(AtomicU64::new(1)),
        }
    }

    /// A mock that gives what a container does: its class, a closed network or a list of hosts, enforced limits, mounts.
    #[must_use]
    pub fn container() -> Self {
        Self::new(Capabilities {
            class: IsolationClass::Container,
            available: Ok(()),
            network: NetworkSupport::AllowList,
            mounts: true,
            volumes: true,
            pids: Level::Enforced,
            memory: Level::Enforced,
            cpu: Level::Enforced,
            disk: Level::Unsupported,
            pause: true,
            snapshot: false,
            reasons: vec!["the disk is not limited".to_owned()],
        })
    }

    /// Makes it stand in for another kind of place (a host test that needs `docker` without a daemon).
    #[must_use]
    pub fn with_kind(mut self, kind: BackendKind) -> Self {
        self.kind = kind;
        self
    }

    /// Keeps these places out of every environment it makes, besides the built-in ones.
    #[must_use]
    pub fn with_protected(mut self, protected: ProtectedPlaces) -> Self {
        self.protected = protected;
        self
    }
}

impl EnvBackend for MockBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }

    fn create<'a>(&'a self, spec: &'a EnvSpec, cancel: &'a CancellationToken) -> EnvFuture<'a, Arc<dyn Environment>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(EnvError::Unavailable("cancelled".to_owned()));
            }
            spec.check(&self.capabilities, &self.protected)?;
            let id = format!("mock-{}", self.next.fetch_add(1, Ordering::Relaxed));
            let caps = &self.capabilities;
            let enforcement = Enforcement {
                class: caps.class,
                filesystem: if caps.class >= IsolationClass::Container {
                    Level::Enforced
                } else {
                    Level::Unsupported
                },
                network: match spec.network {
                    NetworkPolicy::Inherit => Level::Unsupported,
                    _ => Level::Enforced,
                },
                pids: caps.pids,
                memory: caps.memory,
                cpu: caps.cpu,
                disk: caps.disk,
                reasons: caps.reasons.clone(),
            };
            let made: Arc<dyn Environment> = Arc::new(MockEnvironment {
                id,
                kind: self.kind,
                state: Mutex::new(EnvState::Created),
                executor: RecordingExecutor::default(),
                enforcement,
                pause: caps.pause,
                snapshot: caps.snapshot,
                points: Mutex::new(Vec::new()),
                restored: Mutex::new(Vec::new()),
            });
            Ok(made)
        })
    }
}

/// An environment of the mock place.
#[derive(Debug)]
pub struct MockEnvironment {
    id: String,
    kind: BackendKind,
    state: Mutex<EnvState>,
    executor: RecordingExecutor,
    enforcement: Enforcement,
    pause: bool,
    snapshot: bool,
    /// The restore points given, and the ones put back, in order.
    points: Mutex<Vec<String>>,
    restored: Mutex<Vec<String>>,
}

impl MockEnvironment {
    fn go(&self, to: EnvState) -> Result<()> {
        let mut state = locked(&self.state);
        *state = state.become_(to)?;
        Ok(())
    }

    /// The restore points that were put back, in order.
    #[must_use]
    pub fn restored(&self) -> Vec<String> {
        locked(&self.restored).clone()
    }

    /// The commands this environment ran, as [`RecordingExecutor::ran`] gives them.
    #[must_use]
    pub fn ran(&self) -> Vec<String> {
        self.executor.ran()
    }
}

impl Environment for MockEnvironment {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn state(&self) -> EnvState {
        *locked(&self.state)
    }

    fn enforcement(&self) -> Enforcement {
        self.enforcement.clone()
    }

    fn start<'a>(&'a self, _cancel: &'a CancellationToken) -> EnvFuture<'a, ()> {
        Box::pin(async move { self.go(EnvState::Running) })
    }

    fn stop(&self) -> EnvFuture<'_, ()> {
        Box::pin(async move { self.go(EnvState::Stopped) })
    }

    fn delete(&self) -> EnvFuture<'_, ()> {
        Box::pin(async move { self.go(EnvState::Deleted) })
    }

    fn executor(&self) -> Result<Arc<dyn Executor>> {
        match self.state() {
            EnvState::Running => Ok(Arc::new(self.executor.clone())),
            state => Err(EnvError::Unavailable(format!(
                "the environment is {state}, not running"
            ))),
        }
    }

    fn pause(&self) -> EnvFuture<'_, ()> {
        Box::pin(async move {
            if self.pause {
                self.go(EnvState::Paused)
            } else {
                Err(EnvError::Unsupported {
                    operation: "pause",
                    backend: self.kind().to_string(),
                })
            }
        })
    }

    fn snapshot<'a>(&'a self, label: &'a str) -> EnvFuture<'a, String> {
        Box::pin(async move {
            if self.snapshot {
                let id = format!("{}-{label}", self.id);
                locked(&self.points).push(id.clone());
                Ok(id)
            } else {
                Err(EnvError::Unsupported {
                    operation: "snapshot",
                    backend: self.kind().to_string(),
                })
            }
        })
    }

    fn restore<'a>(&'a self, id: &'a str) -> EnvFuture<'a, ()> {
        Box::pin(async move {
            if !self.snapshot {
                return Err(EnvError::Unsupported {
                    operation: "restore",
                    backend: self.kind().to_string(),
                });
            }
            if !locked(&self.points).iter().any(|point| point == id) {
                return Err(EnvError::InvalidSpec(format!(
                    "this environment has no restore point `{id}`"
                )));
            }
            if self.state() == EnvState::Deleted {
                return Err(EnvError::Unavailable("the environment is deleted".to_owned()));
            }
            locked(&self.restored).push(id.to_owned());
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{EnvBackend, MockBackend};
    use crate::class::{Capabilities, Level};
    use crate::error::EnvError;
    use crate::mount::ProtectedPlaces;
    use crate::spec::{EnvOwner, EnvSpec, Mount, NetworkPolicy, Persistence, Resources};
    use crate::state::EnvState;
    use seshat_tools_process::process::ProcessCommand;
    use tokio_util::sync::CancellationToken;

    fn mount(host: &str, guest: &str) -> Mount {
        Mount {
            host: PathBuf::from(host),
            guest: guest.to_owned(),
            writable: true,
        }
    }

    fn spec() -> EnvSpec {
        EnvSpec {
            owner: EnvOwner {
                session: "s1".into(),
                role: Some("dev".into()),
                team: Some("crew".into()),
            },
            profile: None,
            image: None,
            workspace: mount("/work/app", "/workspace"),
            mounts: Vec::new(),
            volumes: Vec::new(),
            resources: Resources::default(),
            network: NetworkPolicy::Inherit,
            persistence: Persistence::Session,
            labels: std::collections::BTreeMap::default(),
            ttl: None,
        }
    }

    #[tokio::test]
    async fn an_environment_follows_the_state_machine() {
        let cancel = CancellationToken::new();
        let env = MockBackend::container().create(&spec(), &cancel).await.unwrap();
        assert_eq!(env.state(), EnvState::Created);
        assert!(env.stop().await.is_err(), "a created environment cannot be stopped");
        assert!(env.executor().is_err(), "nothing runs before it starts");
        env.start(&cancel).await.unwrap();
        env.pause().await.unwrap();
        env.start(&cancel).await.unwrap();
        env.stop().await.unwrap();
        assert!(env.pause().await.is_err());
        env.delete().await.unwrap();
        assert!(env.start(&cancel).await.is_err(), "a deleted environment stays deleted");
    }

    #[tokio::test]
    async fn the_executor_records_what_runs_in_the_environment() {
        let cancel = CancellationToken::new();
        let backend = MockBackend::container();
        let (one, two) = (
            backend.create(&spec(), &cancel).await.unwrap(),
            backend.create(&spec(), &cancel).await.unwrap(),
        );
        assert_ne!(one.id(), two.id());
        one.start(&cancel).await.unwrap();
        let command = ProcessCommand::new("ls", "/work/app");
        one.executor().unwrap().execute(&command, &cancel).await.unwrap();
        assert!(one.executor().is_ok());
        assert!(two.executor().is_err());
    }

    #[tokio::test]
    async fn a_mount_of_a_protected_place_is_refused() {
        let cancel = CancellationToken::new();
        let backend =
            MockBackend::container().with_protected(ProtectedPlaces::new().with_place("/home/ada/.seshat-rs"));
        for bad in [
            "/home/ada/.ssh",
            "/var/run/docker.sock",
            "/etc",
            "/home/ada/.seshat-rs/data",
            "C:\\Windows",
        ] {
            let mut asked = spec();
            asked.mounts.push(mount(bad, "/extra"));
            let refused = backend.create(&asked, &cancel).await.err();
            assert!(
                matches!(refused, Some(EnvError::ProtectedMount { .. })),
                "{bad}: {refused:?}"
            );
        }
        let mut workspace = spec();
        workspace.workspace = mount("/home/ada/.ssh", "/workspace");
        assert!(
            backend.create(&workspace, &cancel).await.is_err(),
            "the workspace is a mount too"
        );
    }

    #[tokio::test]
    async fn a_policy_the_place_cannot_enforce_is_refused_not_weakened() {
        let cancel = CancellationToken::new();
        let mut caps = Capabilities::host();
        caps.mounts = true;
        let backend = MockBackend::new(caps);
        let mut closed = spec();
        closed.network = NetworkPolicy::Deny;
        assert!(matches!(
            backend.create(&closed, &cancel).await.err(),
            Some(EnvError::Unenforceable { .. })
        ));
        let mut limited = spec();
        limited.resources.memory_mb = Some(512);
        assert!(matches!(
            backend.create(&limited, &cancel).await.err(),
            Some(EnvError::Unenforceable { .. })
        ));
        // A place that does enforce them accepts the same specification, except the disk it does not limit.
        let container = MockBackend::container();
        closed.network = NetworkPolicy::AllowHosts(vec!["crates.io".into()]);
        closed.resources.memory_mb = Some(512);
        let made = container.create(&closed, &cancel).await.unwrap();
        assert_eq!(made.enforcement().memory, Level::Enforced);
        closed.resources.disk_mb = Some(1024);
        assert!(matches!(
            container.create(&closed, &cancel).await.err(),
            Some(EnvError::Unenforceable { .. })
        ));
    }

    #[tokio::test]
    async fn a_call_the_place_does_not_have_gives_a_typed_error() {
        let cancel = CancellationToken::new();
        let env = MockBackend::container().create(&spec(), &cancel).await.unwrap();
        assert_eq!(
            env.snapshot("before").await,
            Err(EnvError::Unsupported {
                operation: "snapshot",
                backend: "mock".to_owned()
            })
        );
    }

    #[tokio::test]
    async fn named_volumes_are_checked_before_anything_is_made() {
        use crate::{Volume, volume_name_ok};
        let cancel = CancellationToken::new();
        let volume = |name: &str, guest: &str| Volume {
            name: name.into(),
            guest: guest.into(),
            writable: true,
        };
        for name in ["", "Cache", "a_b", "-a", "a-", "a b", "../x", &"a".repeat(41)] {
            assert!(!volume_name_ok(name), "{name:?}");
        }
        assert!(volume_name_ok("cache-1"));
        let backend = MockBackend::container();
        for bad in [
            volume("Bad", "/cache"),
            volume("cache", "cache"),
            volume("cache", "/a/../b"),
            volume("cache", "/workspace"),
        ] {
            let mut s = spec();
            s.volumes.push(bad);
            assert!(matches!(
                backend.create(&s, &cancel).await.err(),
                Some(EnvError::InvalidSpec(_))
            ));
        }
        let mut twice = spec();
        twice.volumes.push(volume("a", "/cache"));
        twice.volumes.push(volume("b", "/cache"));
        assert!(matches!(
            backend.create(&twice, &cancel).await.err(),
            Some(EnvError::InvalidSpec(_))
        ));
        let mut good = spec();
        good.volumes.push(volume("cache", "/cache"));
        backend.create(&good, &cancel).await.unwrap();
        // A place with no volumes says so instead of dropping them.
        let mut caps = backend.capabilities();
        caps.volumes = false;
        assert!(matches!(
            MockBackend::new(caps).create(&good, &cancel).await.err(),
            Some(EnvError::Unenforceable { .. })
        ));
    }

    #[tokio::test]
    async fn a_restore_point_is_put_back_only_by_the_environment_that_gave_it_and_a_place_without_a_disk_has_none() {
        let cancel = CancellationToken::new();
        let mut caps = MockBackend::container().capabilities();
        caps.snapshot = true;
        let backend = MockBackend::new(caps);
        let env = backend.create(&spec(), &cancel).await.unwrap();
        let other = backend.create(&spec(), &cancel).await.unwrap();
        let point = env.snapshot("before").await.unwrap();
        env.restore(&point).await.unwrap();
        assert!(matches!(
            other.restore(&point).await.err(),
            Some(EnvError::InvalidSpec(_))
        ));
        assert!(matches!(
            env.restore("nope").await.err(),
            Some(EnvError::InvalidSpec(_))
        ));
        env.delete().await.unwrap();
        assert!(matches!(
            env.restore(&point).await.err(),
            Some(EnvError::Unavailable(_))
        ));
        // A place that cannot snapshot cannot restore either, and says so.
        let plain = MockBackend::container().create(&spec(), &cancel).await.unwrap();
        assert_eq!(
            plain.restore("x").await,
            Err(EnvError::Unsupported {
                operation: "restore",
                backend: "mock".to_owned()
            })
        );
    }

    #[tokio::test]
    async fn a_wrong_specification_is_refused() {
        let cancel = CancellationToken::new();
        let backend = MockBackend::container();
        let mut asked = spec();
        asked.mounts.push(mount("/work/other", "/workspace"));
        assert!(matches!(
            backend.create(&asked, &cancel).await.err(),
            Some(EnvError::InvalidSpec(_))
        ));
        let mut relative = spec();
        relative.mounts.push(mount("/work/other", "../out"));
        assert!(matches!(
            backend.create(&relative, &cancel).await.err(),
            Some(EnvError::InvalidSpec(_))
        ));
        let mut unavailable = Capabilities::host();
        unavailable.available = Err("no daemon".to_owned());
        assert_eq!(
            MockBackend::new(unavailable).create(&spec(), &cancel).await.err(),
            Some(EnvError::Unavailable("no daemon".to_owned()))
        );
    }
}
