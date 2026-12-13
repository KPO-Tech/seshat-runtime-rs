//! The two places that exist today, as environments (phase 31, E2): the host itself, and the confined place of phase 23.
//!
//! Neither changes how commands run. Each wraps the [`Executor`] the host already uses and says, in the terms of
//! `env-api`, what it can do and what it really applies: the host shares everything; the confined place reports the level
//! the sandbox enforces (`Full` is enforced, `Degraded` is advisory, with its reasons), and refuses a network policy or a
//! limit it has no way to apply for one environment.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub use seshat_agent_sandbox::Level as SandboxLevel;
use seshat_agent_sandbox::{Sandbox, Sandboxes};
use seshat_env_api::{
    BackendKind, Capabilities, Enforcement, EnvBackend, EnvError, EnvFuture, EnvSpec, EnvState, Environment,
    IsolationClass, Level, NetworkPolicy, NetworkSupport, ProtectedPlaces, Result,
};
use seshat_tools_process::process::{Executor, HostExecutor};
use tokio_util::sync::CancellationToken;

/// How many sessions of the sidecar run side by side, as the host starts them.
const SIDECAR_SESSIONS: usize = 4;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The host itself: nothing is shared out, nothing limited. The default of a host with the sandbox off.
#[derive(Clone, Debug, Default)]
pub struct HostBackend {
    protected: ProtectedPlaces,
}

impl HostBackend {
    /// The host place, with the built-in protected places.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the places the host keeps apart (its data folder).
    #[must_use]
    pub fn with_protected(mut self, protected: ProtectedPlaces) -> Self {
        self.protected = protected;
        self
    }
}

/// The confined place: the sandbox sidecar of phase 23, behind the executor the host already holds.
#[derive(Clone)]
pub struct ConfinedBackend {
    executor: Arc<dyn Executor>,
    level: SandboxLevel,
    reasons: Vec<String>,
    protected: ProtectedPlaces,
}

impl std::fmt::Debug for ConfinedBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfinedBackend")
            .field("level", &self.level)
            .field("reasons", &self.reasons)
            .finish_non_exhaustive()
    }
}

impl ConfinedBackend {
    /// A confined place that runs commands through `executor`, which enforces `level` (with `reasons` when it is degraded).
    #[must_use]
    pub fn new(executor: Arc<dyn Executor>, level: SandboxLevel, reasons: Vec<String>) -> Self {
        Self {
            executor,
            level,
            reasons,
            protected: ProtectedPlaces::new(),
        }
    }

    /// The place of a started sandbox: its level and what it cannot enforce are read from it, and its sessions are shared by
    /// the environments this place makes.
    #[must_use]
    pub fn from_sandbox(first: Sandbox) -> Self {
        let (level, reasons) = (first.level(), first.degraded_reasons().to_vec());
        Self::new(Arc::new(Sandboxes::new(first, SIDECAR_SESSIONS)), level, reasons)
    }

    /// Adds the places the host keeps apart (its data folder).
    #[must_use]
    pub fn with_protected(mut self, protected: ProtectedPlaces) -> Self {
        self.protected = protected;
        self
    }

    fn filesystem(&self) -> Level {
        match self.level {
            SandboxLevel::Full => Level::Enforced,
            SandboxLevel::Degraded => Level::Advisory,
            _ => Level::Unsupported,
        }
    }
}

/// One environment of either place: the executor it wraps, and its state.
struct Placed {
    id: String,
    kind: BackendKind,
    state: Mutex<EnvState>,
    executor: Arc<dyn Executor>,
    enforcement: Enforcement,
}

impl Placed {
    fn go(&self, to: EnvState) -> Result<()> {
        let mut state = locked(&self.state);
        *state = state.become_(to)?;
        Ok(())
    }
}

impl Environment for Placed {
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

    // Nothing starts or stops: the executor is there already. The state is kept so that a manager treats every place alike.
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
            EnvState::Running => Ok(Arc::clone(&self.executor)),
            state => Err(EnvError::Unavailable(format!(
                "the environment is {state}, not running"
            ))),
        }
    }
}

fn host_capabilities() -> Capabilities {
    Capabilities::host()
}

fn place(
    kind: BackendKind,
    executor: Arc<dyn Executor>,
    enforcement: Enforcement,
    spec: &EnvSpec,
    capabilities: &Capabilities,
    protected: &ProtectedPlaces,
    next: &str,
) -> Result<Arc<dyn Environment>> {
    spec.check(capabilities, protected)?;
    // The sandbox and the host have no policy of their own per environment: a network policy asked for is not applied here.
    if spec.network != NetworkPolicy::Inherit {
        return Err(EnvError::Unenforceable {
            what: "a network policy for one environment".to_owned(),
        });
    }
    Ok(Arc::new(Placed {
        id: format!("{kind}-{next}"),
        kind,
        state: Mutex::new(EnvState::Created),
        executor,
        enforcement,
    }))
}

impl EnvBackend for HostBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Host
    }

    fn capabilities(&self) -> Capabilities {
        host_capabilities()
    }

    fn create<'a>(&'a self, spec: &'a EnvSpec, _cancel: &'a CancellationToken) -> EnvFuture<'a, Arc<dyn Environment>> {
        Box::pin(async move {
            let enforcement = Enforcement {
                class: IsolationClass::Host,
                filesystem: Level::Unsupported,
                network: Level::Unsupported,
                pids: Level::Unsupported,
                memory: Level::Unsupported,
                cpu: Level::Unsupported,
                disk: Level::Unsupported,
                reasons: Vec::new(),
            };
            place(
                BackendKind::Host,
                Arc::new(HostExecutor),
                enforcement,
                spec,
                &host_capabilities(),
                &self.protected,
                &spec.owner.session,
            )
        })
    }
}

impl EnvBackend for ConfinedBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Confined
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            class: IsolationClass::Confined,
            available: if self.level == SandboxLevel::None {
                Err("the sandbox enforces nothing on this machine".to_owned())
            } else {
                Ok(())
            },
            network: NetworkSupport::None,
            // The folders a command may write are the host's list of places, not mounts of one environment.
            mounts: false,
            volumes: false,
            pids: Level::Unsupported,
            memory: Level::Unsupported,
            cpu: Level::Unsupported,
            disk: Level::Unsupported,
            pause: false,
            snapshot: false,
            reasons: self.reasons.clone(),
        }
    }

    fn create<'a>(&'a self, spec: &'a EnvSpec, _cancel: &'a CancellationToken) -> EnvFuture<'a, Arc<dyn Environment>> {
        Box::pin(async move {
            let enforcement = Enforcement {
                class: IsolationClass::Confined,
                filesystem: self.filesystem(),
                network: Level::Unsupported,
                pids: Level::Unsupported,
                memory: Level::Unsupported,
                cpu: Level::Unsupported,
                disk: Level::Unsupported,
                reasons: self.reasons.clone(),
            };
            place(
                BackendKind::Confined,
                Arc::clone(&self.executor),
                enforcement,
                spec,
                &self.capabilities(),
                &self.protected,
                &spec.owner.session,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use seshat_agent_sandbox::Level as SandboxLevel;
    use seshat_env_api::{
        EnvBackend, EnvError, EnvOwner, EnvSpec, EnvState, IsolationClass, Level, Mount, NetworkPolicy, Persistence,
        Resources,
    };
    use seshat_tools_process::process::{HostExecutor, ProcessCommand};
    use tokio_util::sync::CancellationToken;

    use super::{ConfinedBackend, HostBackend};

    fn spec(workspace: &str) -> EnvSpec {
        EnvSpec {
            owner: EnvOwner {
                session: "s1".into(),
                role: None,
                team: None,
            },
            profile: None,
            image: None,
            workspace: Mount {
                host: PathBuf::from(workspace),
                guest: "/workspace".into(),
                writable: true,
            },
            mounts: Vec::new(),
            volumes: Vec::new(),
            resources: Resources::default(),
            network: NetworkPolicy::Inherit,
            persistence: Persistence::Session,
            labels: std::collections::BTreeMap::default(),
            ttl: None,
        }
    }

    fn confined(level: SandboxLevel, reasons: &[&str]) -> ConfinedBackend {
        ConfinedBackend::new(
            Arc::new(HostExecutor),
            level,
            reasons.iter().map(|r| (*r).to_owned()).collect(),
        )
    }

    #[tokio::test]
    async fn the_host_place_runs_commands_on_the_host() {
        let cancel = CancellationToken::new();
        let dir = std::env::temp_dir();
        let env = HostBackend::new()
            .create(&spec(&dir.to_string_lossy()), &cancel)
            .await
            .unwrap();
        assert!(env.executor().is_err(), "nothing runs before it starts");
        env.start(&cancel).await.unwrap();
        let program = if cfg!(windows) { "cmd" } else { "true" };
        let command = if cfg!(windows) {
            ProcessCommand::new(program, &dir).args(["/C", "exit 0"])
        } else {
            ProcessCommand::new(program, &dir)
        };
        let out = env.executor().unwrap().execute(&command, &cancel).await.unwrap();
        assert!(matches!(
            out.outcome,
            seshat_tools_process::process::Outcome::Exited { code: Some(0) }
        ));
        assert_eq!(env.enforcement().class, IsolationClass::Host);
        assert_eq!(
            env.enforcement().filesystem,
            Level::Unsupported,
            "the host claims no confinement"
        );
    }

    #[tokio::test]
    async fn the_confined_place_reports_the_level_the_sandbox_enforces() {
        let cancel = CancellationToken::new();
        let full = confined(SandboxLevel::Full, &[])
            .create(&spec("/work/app"), &cancel)
            .await
            .unwrap();
        assert_eq!(full.enforcement().filesystem, Level::Enforced);
        assert_eq!(full.enforcement().class, IsolationClass::Confined);
        let degraded = confined(SandboxLevel::Degraded, &["reads are not limited"])
            .create(&spec("/work/app"), &cancel)
            .await
            .unwrap();
        assert_eq!(degraded.enforcement().filesystem, Level::Advisory);
        assert_eq!(degraded.enforcement().reasons, ["reads are not limited"]);
    }

    #[tokio::test]
    async fn a_sandbox_that_enforces_nothing_is_unavailable() {
        let cancel = CancellationToken::new();
        let backend = confined(SandboxLevel::None, &[]);
        assert!(backend.capabilities().available.is_err());
        assert!(matches!(
            backend.create(&spec("/work/app"), &cancel).await.err(),
            Some(EnvError::Unavailable(_))
        ));
    }

    #[tokio::test]
    async fn what_neither_place_can_apply_is_refused_not_weakened() {
        let cancel = CancellationToken::new();
        for backend in [
            Box::new(HostBackend::new()) as Box<dyn EnvBackend>,
            Box::new(confined(SandboxLevel::Full, &[])),
        ] {
            let mut closed = spec("/work/app");
            closed.network = NetworkPolicy::Deny;
            assert!(matches!(
                backend.create(&closed, &cancel).await.err(),
                Some(EnvError::Unenforceable { .. })
            ));
            let mut limited = spec("/work/app");
            limited.resources.memory_mb = Some(256);
            assert!(matches!(
                backend.create(&limited, &cancel).await.err(),
                Some(EnvError::Unenforceable { .. })
            ));
            // They mount nothing, so the protected places are not theirs to keep out: the guard decides, turn by turn.
            assert!(backend.create(&spec("/home/ada/.ssh"), &cancel).await.is_ok());
        }
        let mut extra = spec("/work/app");
        extra.mounts.push(Mount {
            host: PathBuf::from("/work/other"),
            guest: "/other".into(),
            writable: false,
        });
        assert!(matches!(
            confined(SandboxLevel::Full, &[]).create(&extra, &cancel).await.err(),
            Some(EnvError::Unenforceable { .. })
        ));
    }

    #[tokio::test]
    async fn an_environment_is_stopped_and_deleted_like_any_other() {
        let cancel = CancellationToken::new();
        let backend = confined(SandboxLevel::Full, &[]);
        let env = backend.create(&spec("/work/app"), &cancel).await.unwrap();
        env.start(&cancel).await.unwrap();
        env.stop().await.unwrap();
        assert!(env.executor().is_err());
        env.delete().await.unwrap();
        assert_eq!(env.state(), EnvState::Deleted);
        assert!(env.start(&cancel).await.is_err());
        assert!(matches!(
            env.snapshot("x").await.err(),
            Some(EnvError::Unsupported { .. })
        ));
    }
}
