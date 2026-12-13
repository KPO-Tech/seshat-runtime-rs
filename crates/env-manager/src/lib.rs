//! The environments of a host (phase 31, E3): one place per session, found by lookup.
//!
//! Before this, a host held one executor for every conversation. The manager keeps the backends it has (the host's own
//! place, the confined one when the sandbox runs, later a container), the one used when nothing says otherwise, and the
//! environment each session was given. A session with no placement of its own gets the default, so nothing changes for it;
//! a place that was asked for and is not there, or cannot be used, refuses the turn: it never falls back to another.

mod artifacts;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use artifacts::{Artifact, ArtifactError, ArtifactLimits, ArtifactStore, Fetched};
use seshat_env_api::{
    BackendKind, EnvBackend, EnvError, EnvSpec, EnvState, Environment, IsolationClass, Persistence, Result,
};
use tokio_util::sync::CancellationToken;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the place of a session may be asked at each level, most specific first. A level that says nothing leaves the choice
/// to the next one, and the last is the host's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    /// What the role asks for.
    pub role: Option<BackendKind>,
    /// What the person chose for this conversation.
    pub session: Option<BackendKind>,
    /// What the project asks for.
    pub project: Option<BackendKind>,
}

/// What the manager knows of an environment, to be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvRecord {
    /// The environment's id.
    pub id: String,
    /// The kind of place.
    pub backend: BackendKind,
    /// The session it serves.
    pub session: String,
    /// Where it is in its life.
    pub state: EnvState,
    /// How long since the last turn that used it ended; zero while one holds it.
    pub idle: Duration,
}

struct Live {
    backend: Arc<dyn EnvBackend>,
    env: Arc<dyn Environment>,
    persistence: Persistence,
    /// Stopped after this long idle; the spec's, else the manager's.
    ttl: Option<Duration>,
    /// Shared with the [`InUse`] of the turns that hold it.
    usage: Arc<Mutex<Usage>>,
    /// Held while it is started or stopped for being idle, so that neither happens during the other.
    gate: Gate,
}

/// Who uses an environment, and since when nobody does.
struct Usage {
    turns: usize,
    last_used: Instant,
}

impl Usage {
    fn idle_at(&self, now: Instant) -> Duration {
        if self.turns > 0 {
            Duration::ZERO
        } else {
            now.saturating_duration_since(self.last_used)
        }
    }
}

/// A turn's hold on the environment of its session (see [`EnvManager::hold`]): while it lives, the environment is not
/// stopped for being idle. Its idle time starts when this is dropped.
#[must_use = "the environment is only held while this lives"]
pub struct InUse {
    usage: Arc<Mutex<Usage>>,
}

impl std::fmt::Debug for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InUse").finish_non_exhaustive()
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        let mut usage = locked(&self.usage);
        usage.turns = usage.turns.saturating_sub(1);
        usage.last_used = Instant::now();
    }
}

/// The lock an environment is started and stopped for idleness under.
type Gate = Arc<tokio::sync::Mutex<()>>;

/// A place kept under the cap for an environment being started, given back when dropped.
struct Slot<'a>(Option<&'a Mutex<usize>>);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if let Some(starting) = self.0 {
            let mut starting = locked(starting);
            *starting = starting.saturating_sub(1);
        }
    }
}

impl Live {
    /// Whether this is a place of its own (a container or more), the only kind a cap and an idle stop concern: the host's
    /// own places cost nothing to keep and stopping them means nothing.
    fn is_boxed(&self) -> bool {
        self.backend.capabilities().class >= IsolationClass::Container
    }

    /// Whether it counts against the cap: a place of its own that is on. A stopped one holds no memory and no process.
    fn is_on(&self) -> bool {
        self.is_boxed() && matches!(self.env.state(), EnvState::Running | EnvState::Paused)
    }

    /// Whether nobody used it for as long as its time to live, as of `now`.
    fn is_due(&self, now: Instant) -> bool {
        let usage = locked(&self.usage);
        usage.turns == 0 && self.ttl.is_some_and(|ttl| usage.idle_at(now) >= ttl)
    }
}

/// The environments of a host.
pub struct EnvManager {
    backends: Mutex<HashMap<BackendKind, Arc<dyn EnvBackend>>>,
    default: Mutex<BackendKind>,
    live: Mutex<HashMap<String, Live>>,
    max_boxed: Mutex<Option<usize>>,
    /// The environments of a place of its own being started now, which count against the cap already.
    starting: Mutex<usize>,
    default_ttl: Mutex<Option<Duration>>,
}

impl std::fmt::Debug for EnvManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvManager")
            .field("default", &*locked(&self.default))
            .field("sessions", &locked(&self.live).len())
            .finish_non_exhaustive()
    }
}

impl EnvManager {
    /// A manager whose only place is `first`, which is also its default.
    #[must_use]
    pub fn new(first: Arc<dyn EnvBackend>) -> Self {
        let kind = first.kind();
        Self {
            backends: Mutex::new(HashMap::from([(kind, first)])),
            default: Mutex::new(kind),
            live: Mutex::new(HashMap::new()),
            max_boxed: Mutex::new(None),
            starting: Mutex::new(0),
            default_ttl: Mutex::new(None),
        }
    }

    /// The most environments of a place of its own (a container or more) that are on at once; `None` for no cap. An
    /// environment that is on is never refused by it. Starting one is, a stopped one of the same session included.
    pub fn set_max_boxed(&self, max: Option<usize>) {
        *locked(&self.max_boxed) = max;
    }

    /// How long an environment of a place of its own may stay idle before [`reap_idle`](Self::reap_idle) stops it, when its
    /// specification names no time of its own.
    pub fn set_default_ttl(&self, ttl: Option<Duration>) {
        *locked(&self.default_ttl) = ttl;
    }

    /// Adds a place, or replaces the one of its kind (the sandbox started again). Environments made by the one it replaces
    /// are made anew, on the new one, at the next [`ensure_running`](Self::ensure_running).
    pub fn set_backend(&self, backend: Arc<dyn EnvBackend>) {
        locked(&self.backends).insert(backend.kind(), backend);
    }

    /// Takes a place away (the sandbox stopped). What was made on it is dropped at the next lookup.
    pub fn remove_backend(&self, kind: BackendKind) {
        locked(&self.backends).remove(&kind);
    }

    /// The place used when no level of a [`Placement`] names one.
    pub fn set_default(&self, kind: BackendKind) {
        *locked(&self.default) = kind;
    }

    /// The place used when no level names one.
    #[must_use]
    pub fn default_kind(&self) -> BackendKind {
        *locked(&self.default)
    }

    /// The first of `kinds` whose place this host has and can use here: what a profile that names several places gets.
    ///
    /// # Errors
    /// None of them is there. The reason is the first one's, so that a person sees why the place they would have asked
    /// for is not used.
    pub fn first_available(&self, kinds: &[BackendKind]) -> Result<BackendKind> {
        let mut first_reason = None;
        for kind in kinds {
            let backend = locked(&self.backends).get(kind).cloned();
            match backend.map(|backend| backend.capabilities().available) {
                Some(Ok(())) => return Ok(*kind),
                Some(Err(why)) => {
                    first_reason.get_or_insert(format!("the {kind} place: {why}"));
                }
                None => {
                    first_reason.get_or_insert(format!("there is no {kind} place on this host"));
                }
            }
        }
        Err(EnvError::Unavailable(
            first_reason.unwrap_or_else(|| "the profile names no kind of place".to_owned()),
        ))
    }

    /// The kind of place `placement` comes to: the role's, else the session's, else the project's, else the default.
    #[must_use]
    pub fn resolve(&self, placement: &Placement) -> BackendKind {
        placement
            .role
            .or(placement.session)
            .or(placement.project)
            .unwrap_or_else(|| self.default_kind())
    }

    /// The environment of the session `spec` is for, running: the one it already has when it is on the place `placement`
    /// comes to, else a new one on that place.
    ///
    /// # Errors
    /// The place is not there or cannot be used on this machine, the specification is refused by it, or it cannot start.
    /// Nothing falls back to another place.
    pub async fn ensure_running(
        &self,
        spec: &EnvSpec,
        placement: &Placement,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn Environment>> {
        let kind = self.resolve(placement);
        let backend = locked(&self.backends)
            .get(&kind)
            .cloned()
            .ok_or_else(|| EnvError::Unavailable(format!("there is no {kind} place on this host")))?;
        if let Err(why) = backend.capabilities().available {
            return Err(EnvError::Unavailable(why));
        }
        let session = spec.owner.session.clone();
        let boxed = backend.capabilities().class >= IsolationClass::Container;
        let held = locked(&self.live)
            .get(&session)
            .filter(|live| Arc::ptr_eq(&live.backend, &backend))
            .map(|live| (Arc::clone(&live.env), Arc::clone(&live.usage), Arc::clone(&live.gate)));
        if let Some((env, usage, gate)) = held {
            let _gate = gate.lock().await;
            locked(&usage).last_used = Instant::now();
            match env.state() {
                EnvState::Running => return Ok(env),
                EnvState::Paused => {
                    env.start(cancel).await?;
                    return Ok(env);
                }
                EnvState::Created | EnvState::Stopped => {
                    let _slot = self.reserve(boxed)?;
                    env.start(cancel).await?;
                    return Ok(env);
                }
                EnvState::Broken | EnvState::Deleted => {}
            }
        }
        // Another place, a place that was replaced, or one that is gone: the old environment is deleted, then a new one made.
        let old = locked(&self.live).remove(&session);
        if let Some(old) = old {
            let _ = old.env.delete().await;
        }
        let _slot = self.reserve(boxed)?;
        let env = backend.create(spec, cancel).await?;
        env.start(cancel).await?;
        let ttl = spec.ttl.or(*locked(&self.default_ttl));
        locked(&self.live).insert(
            session,
            Live {
                backend,
                env: Arc::clone(&env),
                persistence: spec.persistence,
                ttl,
                usage: Arc::new(Mutex::new(Usage {
                    turns: 0,
                    last_used: Instant::now(),
                })),
                gate: Arc::default(),
            },
        );
        Ok(env)
    }

    /// Keeps room under the cap for one environment of a place of its own about to be started. Counting those already
    /// being started, so that two starts at once cannot both take the last place.
    fn reserve(&self, boxed: bool) -> Result<Slot<'_>> {
        let max = *locked(&self.max_boxed);
        let Some(max) = max.filter(|_| boxed) else {
            return Ok(Slot(None));
        };
        let mut starting = locked(&self.starting);
        let on = locked(&self.live).values().filter(|live| live.is_on()).count();
        if on + *starting >= max {
            return Err(EnvError::TooMany { max });
        }
        *starting += 1;
        Ok(Slot(Some(&self.starting)))
    }

    /// Marks the environment of `session` as used by a turn until the returned hold is dropped. `None` when the session
    /// has none.
    #[must_use]
    pub fn hold(&self, session: &str) -> Option<InUse> {
        let usage = Arc::clone(&locked(&self.live).get(session)?.usage);
        locked(&usage).turns += 1;
        Some(InUse { usage })
    }

    /// Ends the environment of a session and forgets it. `false` when it had none.
    pub async fn release(&self, session: &str) -> bool {
        let live = locked(&self.live).remove(session);
        match live {
            Some(live) => {
                let _ = live.env.delete().await;
                true
            }
            None => false,
        }
    }

    /// Stops the environment of `session` if it runs: what it holds stays, and its next turn starts it again. `false` when
    /// the session has none, or it does not run.
    ///
    /// # Errors
    /// The place could not stop it.
    pub async fn stop(&self, session: &str) -> Result<bool> {
        let running = locked(&self.live)
            .get(session)
            .map(|live| Arc::clone(&live.env))
            .filter(|env| env.state() == EnvState::Running);
        match running {
            Some(env) => env.stop().await.map(|()| true),
            None => Ok(false),
        }
    }

    /// A turn of `session` is over: an environment that was asked to be ephemeral ends with it. `true` when one ended.
    pub async fn turn_ended(&self, session: &str) -> bool {
        let ephemeral = locked(&self.live)
            .get(session)
            .is_some_and(|live| live.persistence == Persistence::Ephemeral);
        ephemeral && self.release(session).await
    }

    /// Stops the environments of a place of its own that no turn holds and that nobody used for longer than their time to
    /// live, as of `now`. What they hold stays: the next turn of the session starts them again. Returns the sessions whose
    /// environment was stopped.
    pub async fn reap_idle(&self, now: Instant) -> Vec<String> {
        let due: Vec<(String, Arc<dyn Environment>, Gate)> = locked(&self.live)
            .iter()
            .filter(|(_, live)| live.is_boxed() && live.env.state() == EnvState::Running && live.is_due(now))
            .map(|(session, live)| (session.clone(), Arc::clone(&live.env), Arc::clone(&live.gate)))
            .collect();
        let mut stopped = Vec::new();
        for (session, env, gate) in due {
            let _gate = gate.lock().await;
            // A turn may have come for it since it was listed.
            let still_due = locked(&self.live).get(&session).is_some_and(|live| live.is_due(now));
            if still_due && env.stop().await.is_ok() {
                stopped.push(session);
            }
        }
        stopped.sort();
        stopped
    }

    /// What the places hold that no environment accounts for, by kind: to be shown before anything is removed.
    ///
    /// # Errors
    /// A place that holds some cannot be reached.
    pub async fn leftovers(&self) -> Result<Vec<(BackendKind, String)>> {
        let backends: Vec<Arc<dyn EnvBackend>> = locked(&self.backends).values().cloned().collect();
        let mut found = Vec::new();
        for backend in backends {
            for id in backend.leftovers().await? {
                found.push((backend.kind(), id));
            }
        }
        found.sort_by(|a, b| a.1.cmp(&b.1));
        Ok(found)
    }

    /// The environments there are, by session.
    #[must_use]
    pub fn records(&self) -> Vec<EnvRecord> {
        let mut records: Vec<EnvRecord> = locked(&self.live)
            .iter()
            .map(|(session, live)| EnvRecord {
                id: live.env.id().to_owned(),
                backend: live.env.kind(),
                session: session.clone(),
                state: live.env.state(),
                idle: locked(&live.usage).idle_at(Instant::now()),
            })
            .collect();
        records.sort_by(|a, b| a.session.cmp(&b.session));
        records
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    use seshat_env_api::mock::MockBackend;
    use seshat_env_api::{
        BackendKind, Capabilities, EnvBackend, EnvError, EnvFuture, EnvOwner, EnvSpec, EnvState, Environment, Mount,
        NetworkPolicy, Persistence, Resources,
    };
    use seshat_env_confined::{ConfinedBackend, HostBackend};
    use tokio_util::sync::CancellationToken;

    use std::time::{Duration, Instant};

    use super::{EnvManager, Placement};

    #[test]
    fn the_first_place_that_is_there_and_usable_is_chosen_and_the_first_reason_is_kept() {
        let host = EnvManager::new(Arc::new(HostBackend::new()));
        let kinds = [BackendKind::Docker, BackendKind::MicroVm];
        // Neither is registered: the person is told about the first one asked for.
        let none = host.first_available(&kinds).unwrap_err().to_string();
        assert!(none.contains("no docker place"), "{none}");
        assert!(
            host.first_available(&[])
                .unwrap_err()
                .to_string()
                .contains("names no kind")
        );
        // A registered place that cannot be used is passed over for the next one.
        let mut down = MockBackend::container().capabilities();
        down.available = Err("no daemon".into());
        host.set_backend(Arc::new(MockBackend::new(down).with_kind(BackendKind::Docker)));
        let refused = host.first_available(&kinds).unwrap_err().to_string();
        assert!(refused.contains("no daemon") && refused.contains("docker"), "{refused}");
        host.set_backend(Arc::new(MockBackend::container().with_kind(BackendKind::MicroVm)));
        assert_eq!(host.first_available(&kinds).unwrap(), BackendKind::MicroVm);
        // Once the first is usable, it comes first.
        host.set_backend(Arc::new(MockBackend::container().with_kind(BackendKind::Docker)));
        assert_eq!(host.first_available(&kinds).unwrap(), BackendKind::Docker);
    }

    fn spec(session: &str) -> EnvSpec {
        EnvSpec {
            owner: EnvOwner {
                session: session.into(),
                role: None,
                team: None,
            },
            profile: None,
            image: None,
            workspace: Mount {
                host: PathBuf::from("/work/app"),
                guest: "/workspace".into(),
                writable: true,
            },
            mounts: Vec::new(),
            volumes: Vec::new(),
            resources: Resources::default(),
            network: NetworkPolicy::Inherit,
            persistence: Persistence::Session,
            labels: BTreeMap::new(),
            ttl: None,
        }
    }

    fn manager() -> EnvManager {
        EnvManager::new(Arc::new(HostBackend::new()))
    }

    #[tokio::test]
    async fn a_session_with_no_placement_gets_the_default_place() {
        let cancel = CancellationToken::new();
        let envs = manager();
        let env = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        assert_eq!(env.kind(), BackendKind::Host);
        assert_eq!(env.state(), EnvState::Running);
        assert_eq!(envs.default_kind(), BackendKind::Host);
    }

    #[tokio::test]
    async fn two_sessions_get_two_environments_and_one_is_kept() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(MockBackend::container()));
        let a = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        let b = envs
            .ensure_running(&spec("b"), &Placement::default(), &cancel)
            .await
            .unwrap();
        assert_ne!(a.id(), b.id());
        let again = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        assert_eq!(a.id(), again.id(), "the session keeps its environment");
        let records = envs.records();
        assert_eq!(
            records.iter().map(|r| r.session.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[tokio::test]
    async fn the_most_specific_level_decides() {
        let envs = manager();
        envs.set_backend(Arc::new(ConfinedBackend::new(
            Arc::new(seshat_tools_process::process::HostExecutor),
            seshat_agent_sandbox_level(),
            Vec::new(),
        )));
        envs.set_default(BackendKind::Confined);
        let (host, confined) = (Some(BackendKind::Host), Some(BackendKind::Confined));
        assert_eq!(envs.resolve(&Placement::default()), BackendKind::Confined);
        assert_eq!(
            envs.resolve(&Placement {
                project: host,
                ..Placement::default()
            }),
            BackendKind::Host
        );
        assert_eq!(
            envs.resolve(&Placement {
                session: confined,
                project: host,
                role: None
            }),
            BackendKind::Confined
        );
        assert_eq!(
            envs.resolve(&Placement {
                role: host,
                session: confined,
                project: confined
            }),
            BackendKind::Host
        );
    }

    fn seshat_agent_sandbox_level() -> seshat_env_confined::SandboxLevel {
        seshat_env_confined::SandboxLevel::Full
    }

    #[tokio::test]
    async fn a_place_that_cannot_be_had_refuses_and_never_falls_back() {
        let cancel = CancellationToken::new();
        let envs = manager();
        let docker = Placement {
            role: Some(BackendKind::Docker),
            ..Placement::default()
        };
        assert!(matches!(
            envs.ensure_running(&spec("a"), &docker, &cancel).await.err(),
            Some(EnvError::Unavailable(_))
        ));
        assert!(envs.records().is_empty(), "nothing was made on another place");
        // A specification the place refuses refuses the turn too.
        let mut closed = spec("a");
        closed.network = NetworkPolicy::Deny;
        assert!(
            envs.ensure_running(&closed, &Placement::default(), &cancel)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_session_that_changes_place_or_whose_place_was_replaced_is_given_a_new_environment() {
        let cancel = CancellationToken::new();
        let envs = manager();
        envs.set_backend(Arc::new(MockBackend::container()));
        let first = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        let mock = Placement {
            role: Some(BackendKind::Mock),
            ..Placement::default()
        };
        let second = envs.ensure_running(&spec("a"), &mock, &cancel).await.unwrap();
        assert_eq!((first.kind(), second.kind()), (BackendKind::Host, BackendKind::Mock));
        assert_eq!(first.state(), EnvState::Deleted, "the one it leaves is ended");
        // The sandbox was applied again: a new backend of the same kind replaces the old one.
        envs.set_backend(Arc::new(MockBackend::container()));
        let third = envs.ensure_running(&spec("a"), &mock, &cancel).await.unwrap();
        assert!(!Arc::ptr_eq(&second, &third));
        assert_eq!(second.state(), EnvState::Deleted);
        envs.remove_backend(BackendKind::Mock);
        assert!(envs.ensure_running(&spec("a"), &mock, &cancel).await.is_err());
    }

    #[tokio::test]
    async fn an_environment_that_stopped_is_started_again_and_release_forgets_it() {
        let cancel = CancellationToken::new();
        let envs = manager();
        let env = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        env.stop().await.unwrap();
        let again = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        assert_eq!((again.id(), again.state()), (env.id(), EnvState::Running));
        assert!(envs.release("a").await);
        assert!(!envs.release("a").await);
        assert!(envs.records().is_empty());
    }

    fn boxed(session: &str, ttl: Option<std::time::Duration>, persistence: Persistence) -> EnvSpec {
        let mut spec = spec(session);
        spec.ttl = ttl;
        spec.persistence = persistence;
        spec
    }

    fn mock_place() -> Placement {
        Placement {
            role: Some(BackendKind::Mock),
            ..Placement::default()
        }
    }

    #[tokio::test]
    async fn the_cap_refuses_a_new_environment_of_a_place_of_its_own_and_nothing_else() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(MockBackend::container()));
        envs.set_backend(Arc::new(HostBackend::new()));
        envs.set_max_boxed(Some(2));
        let mock = mock_place();
        for session in ["a", "b"] {
            envs.ensure_running(&spec(session), &mock, &cancel).await.unwrap();
        }
        let refused = envs.ensure_running(&spec("c"), &mock, &cancel).await.err();
        assert_eq!(refused, Some(EnvError::TooMany { max: 2 }));
        // A session that has one is not refused, and the host's own places are not counted.
        envs.ensure_running(&spec("a"), &mock, &cancel).await.unwrap();
        let on_host = Placement {
            role: Some(BackendKind::Host),
            ..Placement::default()
        };
        envs.ensure_running(&spec("c"), &on_host, &cancel).await.unwrap();
        // Ending one makes room.
        assert!(envs.release("b").await);
        envs.ensure_running(&spec("d"), &mock, &cancel).await.unwrap();
    }

    #[tokio::test]
    async fn an_idle_environment_is_stopped_after_its_time_and_started_again_by_the_next_turn() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(MockBackend::container()));
        envs.set_backend(Arc::new(HostBackend::new()));
        envs.set_default_ttl(Some(Duration::from_mins(10)));
        let mock = mock_place();
        let own = envs
            .ensure_running(
                &boxed("own", Some(Duration::from_mins(1)), Persistence::Session),
                &mock,
                &cancel,
            )
            .await
            .unwrap();
        let default = envs.ensure_running(&spec("default"), &mock, &cancel).await.unwrap();
        let host = envs
            .ensure_running(
                &boxed("host", Some(Duration::from_secs(1)), Persistence::Session),
                &Placement {
                    role: Some(BackendKind::Host),
                    ..Placement::default()
                },
                &cancel,
            )
            .await
            .unwrap();
        let now = Instant::now();
        assert!(envs.reap_idle(now).await.is_empty(), "nothing is idle at once");
        let later = now + Duration::from_secs(61);
        assert_eq!(envs.reap_idle(later).await, ["own"], "its own time first");
        assert_eq!(
            (own.state(), default.state(), host.state()),
            (EnvState::Stopped, EnvState::Running, EnvState::Running),
            "the host's own place is never stopped"
        );
        assert_eq!(envs.reap_idle(now + Duration::from_secs(601)).await, ["default"]);
        let again = envs.ensure_running(&spec("own"), &mock, &cancel).await.unwrap();
        assert_eq!((again.id(), again.state()), (own.id(), EnvState::Running));
    }

    #[tokio::test]
    async fn an_environment_is_stopped_by_name_and_only_when_it_runs() {
        let cancel = CancellationToken::new();
        let envs = manager();
        let env = envs
            .ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        assert!(envs.stop("a").await.unwrap());
        assert_eq!(env.state(), EnvState::Stopped);
        assert!(!envs.stop("a").await.unwrap(), "already stopped");
        assert!(!envs.stop("none").await.unwrap());
    }

    #[tokio::test]
    async fn an_environment_a_turn_holds_is_not_stopped_and_its_idle_time_starts_when_the_turn_lets_go() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(MockBackend::container()));
        envs.set_default_ttl(Some(Duration::from_mins(10)));
        let env = envs.ensure_running(&spec("a"), &mock_place(), &cancel).await.unwrap();
        assert!(envs.hold("none").is_none());
        let turn = envs.hold("a").unwrap();
        let long_after = Instant::now() + Duration::from_hours(1);
        assert!(envs.reap_idle(long_after).await.is_empty(), "a turn holds it");
        assert_eq!(envs.records()[0].idle, Duration::ZERO);
        assert_eq!(env.state(), EnvState::Running);
        drop(turn);
        let released = Instant::now();
        assert!(envs.reap_idle(released + Duration::from_mins(9)).await.is_empty());
        assert_eq!(envs.reap_idle(released + Duration::from_mins(11)).await, ["a"]);
    }

    #[tokio::test]
    async fn a_stopped_environment_leaves_room_under_the_cap_and_needs_room_to_start_again() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(MockBackend::container()));
        envs.set_max_boxed(Some(1));
        let mock = mock_place();
        envs.ensure_running(&spec("a"), &mock, &cancel).await.unwrap();
        assert!(envs.stop("a").await.unwrap());
        envs.ensure_running(&spec("b"), &mock, &cancel).await.unwrap();
        let refused = envs.ensure_running(&spec("a"), &mock, &cancel).await.err();
        assert_eq!(refused, Some(EnvError::TooMany { max: 1 }));
        // The refusal keeps what the session had, and it starts once there is room.
        assert_eq!(envs.records().len(), 2);
        assert!(envs.stop("b").await.unwrap());
        let again = envs.ensure_running(&spec("a"), &mock, &cancel).await.unwrap();
        assert_eq!(again.state(), EnvState::Running);
    }

    /// A container place that lets other tasks run while it makes an environment, as a real one does.
    struct Slow(MockBackend);

    impl EnvBackend for Slow {
        fn kind(&self) -> BackendKind {
            self.0.kind()
        }

        fn capabilities(&self) -> Capabilities {
            self.0.capabilities()
        }

        fn create<'a>(
            &'a self,
            spec: &'a EnvSpec,
            cancel: &'a CancellationToken,
        ) -> EnvFuture<'a, Arc<dyn Environment>> {
            Box::pin(async move {
                tokio::task::yield_now().await;
                self.0.create(spec, cancel).await
            })
        }
    }

    #[tokio::test]
    async fn two_starts_at_once_cannot_both_take_the_last_place_under_the_cap() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(Slow(MockBackend::container())));
        envs.set_max_boxed(Some(1));
        let mock = mock_place();
        let (one, two) = (spec("a"), spec("b"));
        let (first, second) = tokio::join!(
            envs.ensure_running(&one, &mock, &cancel),
            envs.ensure_running(&two, &mock, &cancel)
        );
        assert_eq!(
            usize::from(first.is_ok()) + usize::from(second.is_ok()),
            1,
            "only one of the two starts"
        );
        assert_eq!(envs.records().len(), 1);
    }

    #[tokio::test]
    async fn an_ephemeral_environment_ends_with_the_turn_and_a_session_one_stays() {
        let cancel = CancellationToken::new();
        let envs = EnvManager::new(Arc::new(MockBackend::container()));
        let mock = mock_place();
        let gone = envs
            .ensure_running(&boxed("e", None, Persistence::Ephemeral), &mock, &cancel)
            .await
            .unwrap();
        envs.ensure_running(&boxed("s", None, Persistence::Session), &mock, &cancel)
            .await
            .unwrap();
        assert!(envs.turn_ended("e").await);
        assert!(!envs.turn_ended("s").await);
        assert!(!envs.turn_ended("none").await);
        assert_eq!(gone.state(), EnvState::Deleted);
        assert_eq!(envs.records().len(), 1);
    }

    #[tokio::test]
    async fn the_records_say_how_long_an_environment_has_been_idle_and_a_place_without_leftovers_lists_none() {
        let cancel = CancellationToken::new();
        let envs = manager();
        envs.ensure_running(&spec("a"), &Placement::default(), &cancel)
            .await
            .unwrap();
        assert!(envs.records()[0].idle < Duration::from_secs(5));
        assert!(envs.leftovers().await.unwrap().is_empty());
    }
}
