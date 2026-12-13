//! The container place (phase 31, E5): an environment that runs a session's commands inside a hardened Docker container.
//!
//! Linux first: on any other host the place reports itself unavailable, and Windows stays on the confined place. The
//! daemon is reached through [`Daemon`], a small trait that `bollard` implements ([`BollardDaemon`]); tests use a fake.
//!
//! What a container is, whatever a profile says, is in [`container_body`]: no capability, no new privilege, a read-only
//! root with one small writable place, limits on memory, processes and cpu, the workspace and the declared mounts only,
//! never the daemon's socket. Commands run as execs, their output goes to the same capture and sink as on the host, a
//! command that runs too long or is cancelled is killed inside, and the containers a host left behind are found by their
//! labels and removed ([`DockerBackend::clean_leftovers`]).
//!
//! A list of allowed hosts (E6) is applied by a proxy: the container sits on an internal network with no route out, and
//! the only door is [`Proxy`], on the network's gateway address, which refuses every host not on the list and every
//! address that is not public. If the proxy ends, the environment is stopped and broken, never opened.
//!
//! No restore point: the root of the container is read only and the workspace is the host's folder, so a `commit` would keep
//! nothing worth keeping; a place with a disk of its own (a machine, E13) will. Not here yet: pause. A
//! policy this place cannot apply is refused, not weakened.
//!
//! Named volumes (`EnvSpec::volumes`) are made before the container that mounts them and are labelled with the host's
//! instance. They outlive every environment: neither a delete nor [`DockerBackend::clean_leftovers`] removes one; only
//! [`DockerBackend::remove_volume`] does, on the owner's word.

mod body;
mod daemon;
mod proxy;

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use body::{
    DockerOptions, LABEL_INSTANCE, LABEL_MANAGED, LABEL_PROFILE, LABEL_SESSION, LABEL_VOLUME, NetworkPlan,
    container_body, exec_request, guest_path, labels_of, managed_filter, volume_labels, volume_name, volumes_filter,
};
pub use daemon::{BollardDaemon, Daemon, DaemonInfo, DockerError, DockerFuture, ExecRequest, ExecStatus, NetworkInfo};
pub use proxy::{Proxy, ProxyConfig};
use seshat_core_types::{Error as CoreError, ErrorKind};
use seshat_env_api::{
    BackendKind, Capabilities, Enforcement, EnvBackend, EnvError, EnvFuture, EnvSpec, EnvState, Environment,
    IsolationClass, Level, NetworkPolicy, NetworkSupport, ProtectedPlaces, Result,
};
use seshat_tools_process::process::{Capture, ExecFuture, Executor, Outcome, ProcessCommand, ProcessOutput, Stream};
use tokio_util::sync::CancellationToken;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unavailable(error: &DockerError) -> EnvError {
    EnvError::Unavailable(format!("the Docker daemon said: {error}"))
}

/// The containers and networks a backend holds, shared with its environments so that the cleaning knows which are alive.
type Live = Arc<Mutex<HashSet<String>>>;

/// What this place can do, from what the daemon reported. Pure, so that each way of being unavailable is tested.
#[must_use]
pub fn capabilities_of(probe: &std::result::Result<DaemonInfo, String>, host_is_linux: bool) -> Capabilities {
    let mut reasons = Vec::new();
    let available = match probe {
        _ if !host_is_linux => {
            Err("the container place is for Linux hosts; Windows keeps the confined place".to_owned())
        }
        Err(why) => Err(format!("no Docker daemon answered: {why}")),
        Ok(info) if !info.os_type.eq_ignore_ascii_case("linux") => {
            Err(format!("the daemon runs {} containers, not linux ones", info.os_type))
        }
        Ok(info) => {
            if !info.rootless {
                reasons.push(
                    "the daemon runs as root, so an escape from a container reaches the machine as root; a rootless \
                     daemon is better"
                        .to_owned(),
                );
            }
            Ok(())
        }
    };
    Capabilities {
        class: IsolationClass::Container,
        available,
        // A list of allowed hosts needs the proxy to listen on the gateway of an internal network, which the host can do
        // only where the daemon's networks are the host's own: Linux.
        network: if host_is_linux {
            NetworkSupport::AllowList
        } else {
            NetworkSupport::OnOff
        },
        mounts: true,
        volumes: true,
        pids: Level::Enforced,
        memory: Level::Enforced,
        cpu: Level::Enforced,
        disk: Level::Unsupported,
        pause: false,
        snapshot: false,
        reasons,
    }
}

/// The container place: it makes environments that each own one container.
pub struct DockerBackend {
    daemon: Arc<dyn Daemon>,
    options: DockerOptions,
    protected: ProtectedPlaces,
    capabilities: Capabilities,
    live: Live,
    counter: AtomicU64,
}

impl std::fmt::Debug for DockerBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DockerBackend")
            .field("available", &self.capabilities.available)
            .finish_non_exhaustive()
    }
}

impl DockerBackend {
    /// Probes `daemon` and makes the place. It is always made: when there is no daemon it says so in its capabilities, and
    /// every environment it is asked for is refused with that reason.
    pub async fn probe(daemon: Arc<dyn Daemon>, options: DockerOptions, protected: ProtectedPlaces) -> Self {
        let probe = daemon.probe().await.map_err(|error| error.to_string());
        let capabilities = capabilities_of(&probe, cfg!(target_os = "linux"));
        Self::with_capabilities(daemon, options, protected, capabilities)
    }

    /// A place with the capabilities given: for a host that probed already, and for tests.
    #[must_use]
    pub fn with_capabilities(
        daemon: Arc<dyn Daemon>,
        options: DockerOptions,
        protected: ProtectedPlaces,
        capabilities: Capabilities,
    ) -> Self {
        Self {
            daemon,
            options,
            protected,
            capabilities,
            live: Live::default(),
            counter: AtomicU64::new(0),
        }
    }

    /// Removes the containers this host made (by label) that no environment of this place holds: what a crash or a kill
    /// left behind. Returns the ids removed. The label's value is the host's stable instance name, so another host sharing
    /// the daemon is not touched.
    ///
    /// # Errors
    /// [`EnvError::Unavailable`] when the daemon cannot be reached or refuses.
    pub async fn clean_leftovers(&self) -> Result<Vec<String>> {
        let (containers, networks) = self.find_leftovers().await?;
        let mut removed = Vec::new();
        for id in containers {
            self.daemon.remove(&id).await.map_err(|error| unavailable(&error))?;
            removed.push(id);
        }
        // The networks of the proxies, once no container needs them.
        for id in networks {
            self.daemon
                .remove_network(&id)
                .await
                .map_err(|error| unavailable(&error))?;
            removed.push(id);
        }
        Ok(removed)
    }

    /// The names of the named volumes this host made, as the profiles gave them (not the daemon's names).
    ///
    /// # Errors
    /// [`EnvError::Unavailable`] when the daemon cannot be reached or refuses.
    pub async fn volumes(&self) -> Result<Vec<String>> {
        let prefix = volume_name(&self.options, "");
        let names = self
            .daemon
            .list_volumes_by_label(&volumes_filter(&self.options))
            .await
            .map_err(|error| unavailable(&error))?;
        Ok(names
            .into_iter()
            .filter_map(|name| name.strip_prefix(&prefix).map(str::to_owned))
            .collect())
    }

    /// Removes the named volume `name` of this host, and what it holds. Never done by itself.
    ///
    /// # Errors
    /// [`EnvError::InvalidSpec`] for a name that is not a volume name; [`EnvError::Unavailable`] when the daemon cannot be
    /// reached, refuses, or the volume is in use.
    pub async fn remove_volume(&self, name: &str) -> Result<()> {
        if !seshat_env_api::volume_name_ok(name) {
            return Err(EnvError::InvalidSpec(format!("`{name}` is not a volume name")));
        }
        self.daemon
            .remove_volume(&volume_name(&self.options, name))
            .await
            .map_err(|error| unavailable(&error))
    }

    /// The containers and the networks this host made that no environment of this place holds.
    async fn find_leftovers(&self) -> Result<(Vec<String>, Vec<String>)> {
        let label = managed_filter(&self.options.instance);
        let mut containers = self
            .daemon
            .list_by_label(&label)
            .await
            .map_err(|error| unavailable(&error))?;
        containers.retain(|id| !locked(&self.live).contains(id));
        let mut networks = self
            .daemon
            .list_networks_by_label(&label)
            .await
            .map_err(|error| unavailable(&error))?;
        networks.retain(|id| !locked(&self.live).contains(id));
        Ok((containers, networks))
    }
}

impl EnvBackend for DockerBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Docker
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }

    fn leftovers(&self) -> EnvFuture<'_, Vec<String>> {
        Box::pin(async move {
            let (mut containers, networks) = self.find_leftovers().await?;
            containers.extend(networks);
            Ok(containers)
        })
    }

    fn create<'a>(&'a self, spec: &'a EnvSpec, _cancel: &'a CancellationToken) -> EnvFuture<'a, Arc<dyn Environment>> {
        Box::pin(async move {
            spec.check(&self.capabilities, &self.protected)?;
            // The shape of the container is checked now, so that a specification that cannot be hardened is refused here
            // and not at the first command.
            let plan = matches!(spec.network, NetworkPolicy::AllowHosts(_)).then(NetworkPlan::for_check);
            container_body(spec, &self.options, plan.as_ref())?;
            let number = self.counter.fetch_add(1, Ordering::Relaxed);
            let id = format!(
                "seshat-{}-{}-{number}",
                short(&self.options.instance),
                short(&spec.owner.session)
            );
            let enforcement = Enforcement {
                class: IsolationClass::Container,
                filesystem: Level::Enforced,
                network: if matches!(spec.network, NetworkPolicy::Inherit) {
                    Level::Unsupported
                } else {
                    Level::Enforced
                },
                pids: Level::Enforced,
                memory: Level::Enforced,
                cpu: Level::Enforced,
                disk: Level::Unsupported,
                reasons: self.capabilities.reasons.clone(),
            };
            let env: Arc<dyn Environment> = Arc::new(DockerEnvironment {
                id,
                spec: spec.clone(),
                options: self.options.clone(),
                daemon: Arc::clone(&self.daemon),
                live: Arc::clone(&self.live),
                enforcement,
                inner: Arc::new(Mutex::new(Inner {
                    state: EnvState::Created,
                    container: None,
                    network: None,
                    proxy: None,
                    proxy_port: None,
                })),
            });
            Ok(env)
        })
    }
}

/// A name a container may carry: letters, digits and `-`, cut short.
fn short(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(24)
        .collect()
}

struct Inner {
    state: EnvState,
    container: Option<String>,
    /// The internal network of a list of allowed hosts, and the proxy that is its only door.
    network: Option<String>,
    proxy: Option<Proxy>,
    /// The proxy's port, kept so that it comes back at the same address after a stop: the container knows it.
    proxy_port: Option<u16>,
}

/// One environment: one container, made when it first starts.
struct DockerEnvironment {
    id: String,
    spec: EnvSpec,
    options: DockerOptions,
    daemon: Arc<dyn Daemon>,
    live: Live,
    enforcement: Enforcement,
    inner: Arc<Mutex<Inner>>,
}

impl DockerEnvironment {
    fn go(&self, to: EnvState) -> Result<()> {
        let mut inner = locked(&self.inner);
        inner.state = inner.state.become_(to)?;
        Ok(())
    }

    fn container(&self) -> Option<String> {
        locked(&self.inner).container.clone()
    }

    /// The hosts this environment may reach, when it has a list.
    fn allowed_hosts(&self) -> Option<&[String]> {
        match &self.spec.network {
            NetworkPolicy::AllowHosts(hosts) => Some(hosts),
            _ => None,
        }
    }

    /// Makes the internal network once, and starts the proxy on its gateway (again, at the same port, after a stop).
    /// Fails closed: with no proxy there is no network, and nothing is started.
    async fn open_door(&self, hosts: &[String]) -> Result<NetworkPlan> {
        let existing = locked(&self.inner).network.clone();
        let (network, gateway) = if let Some(name) = existing {
            let gateway = self
                .daemon
                .network_gateway(&name)
                .await
                .map_err(|error| unavailable(&error))?;
            (name, gateway)
        } else {
            let labels = body::labels_of(&self.spec, &self.options);
            let made = self
                .daemon
                .create_network(&self.id, labels)
                .await
                .map_err(|error| unavailable(&error))?;
            locked(&self.live).insert(made.id.clone());
            locked(&self.inner).network = Some(made.id.clone());
            (made.id, made.gateway)
        };
        let gateway = gateway.ok_or_else(|| {
            EnvError::Unavailable("the internal network has no gateway address for the proxy".to_owned())
        })?;
        let port = locked(&self.inner).proxy_port.unwrap_or(0);
        let proxy = Proxy::start(SocketAddr::new(gateway, port), ProxyConfig::allowing(hosts))
            .await
            .map_err(|error| EnvError::Unavailable(format!("the proxy could not listen on {gateway}: {error}")))?;
        let plan = NetworkPlan {
            name: network,
            proxy: proxy.addr(),
        };
        {
            let mut inner = locked(&self.inner);
            inner.proxy_port = Some(proxy.addr().port());
            inner.proxy = Some(proxy);
        }
        Ok(plan)
    }

    fn watch(&self, ended: impl std::future::Future<Output = ()> + Send + 'static, container: String) {
        let (inner, daemon) = (Arc::clone(&self.inner), Arc::clone(&self.daemon));
        tokio::spawn(async move {
            ended.await;
            let was_running = {
                let mut inner = locked(&inner);
                let running = inner.state == EnvState::Running;
                if running {
                    inner.state = EnvState::Broken;
                }
                running
            };
            if was_running {
                let _ = daemon.stop(&container).await;
            }
        });
    }

    /// Ends the proxy and waits until its address is free again.
    async fn close_door(&self) {
        let proxy = locked(&self.inner).proxy.take();
        if let Some(proxy) = proxy {
            proxy.stop();
            proxy.ended().await;
        }
    }

    async fn drop_network(&self) -> Result<()> {
        let network = locked(&self.inner).network.take();
        if let Some(id) = network {
            self.daemon
                .remove_network(&id)
                .await
                .map_err(|error| unavailable(&error))?;
            locked(&self.live).remove(&id);
        }
        Ok(())
    }

    async fn start_inner(&self) -> Result<()> {
        // Refuses a start from a state that cannot start, before anything is asked of the daemon.
        let from = locked(&self.inner).state;
        if !from.can_become(EnvState::Running) {
            return Err(EnvError::IllegalTransition {
                from,
                to: EnvState::Running,
            });
        }
        let plan = match self.allowed_hosts() {
            Some(hosts) => match self.open_door(hosts).await {
                Ok(plan) => Some(plan),
                Err(error) => return self.break_with(error).await,
            },
            None => None,
        };
        let id = if let Some(id) = self.container() {
            id
        } else {
            let body = container_body(&self.spec, &self.options, plan.as_ref())?;
            // The volumes are made before the container that mounts them; one that exists is kept as it is.
            for volume in &self.spec.volumes {
                let name = volume_name(&self.options, &volume.name);
                let labels = volume_labels(&self.options, &volume.name);
                if let Err(error) = self.daemon.create_volume(&name, labels).await {
                    return self.break_with(unavailable(&error)).await;
                }
            }
            match self.daemon.create(&self.id, body).await {
                Ok(id) => {
                    locked(&self.live).insert(id.clone());
                    locked(&self.inner).container = Some(id.clone());
                    id
                }
                Err(error) => return self.break_with(unavailable(&error)).await,
            }
        };
        if let Err(error) = self.daemon.start(&id).await {
            // A container that cannot start is of no use: it is not left behind.
            let _ = self.daemon.remove(&id).await;
            locked(&self.live).remove(&id);
            locked(&self.inner).container = None;
            return self.break_with(unavailable(&error)).await;
        }
        // The first start: the proxy was made before the container, so its watcher is set up now.
        if let Some(ended) = locked(&self.inner).proxy.as_ref().map(Proxy::ended) {
            self.watch(ended, id);
        }
        self.go(EnvState::Running)
    }

    /// An environment that could not start: what was made is taken back, and it is broken.
    async fn break_with(&self, error: EnvError) -> Result<()> {
        self.close_door().await;
        let _ = self.drop_network().await;
        let _ = self.go(EnvState::Broken);
        Err(error)
    }
}

impl Environment for DockerEnvironment {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> BackendKind {
        BackendKind::Docker
    }

    fn state(&self) -> EnvState {
        locked(&self.inner).state
    }

    fn enforcement(&self) -> Enforcement {
        self.enforcement.clone()
    }

    fn start<'a>(&'a self, cancel: &'a CancellationToken) -> EnvFuture<'a, ()> {
        Box::pin(async move {
            tokio::select! {
                result = self.start_inner() => result,
                () = cancel.cancelled() => Err(EnvError::Unavailable("the start was cancelled".to_owned())),
            }
        })
    }

    fn stop(&self) -> EnvFuture<'_, ()> {
        Box::pin(async move {
            let from = self.state();
            if !from.can_become(EnvState::Stopped) {
                return Err(EnvError::IllegalTransition {
                    from,
                    to: EnvState::Stopped,
                });
            }
            if let Some(id) = self.container() {
                self.daemon.stop(&id).await.map_err(|error| unavailable(&error))?;
            }
            // The state changes before the proxy ends, so that its ending is not taken for a failure.
            self.go(EnvState::Stopped)?;
            self.close_door().await;
            Ok(())
        })
    }

    fn delete(&self) -> EnvFuture<'_, ()> {
        Box::pin(async move {
            let from = self.state();
            if !from.can_become(EnvState::Deleted) {
                return Err(EnvError::IllegalTransition {
                    from,
                    to: EnvState::Deleted,
                });
            }
            if let Some(id) = self.container() {
                self.daemon.remove(&id).await.map_err(|error| unavailable(&error))?;
                locked(&self.live).remove(&id);
                locked(&self.inner).container = None;
            }
            self.go(EnvState::Deleted)?;
            self.close_door().await;
            self.drop_network().await
        })
    }

    fn executor(&self) -> Result<Arc<dyn Executor>> {
        let inner = locked(&self.inner);
        match (inner.state, &inner.container) {
            (EnvState::Running, Some(container)) => Ok(Arc::new(DockerExecutor {
                daemon: Arc::clone(&self.daemon),
                container: container.clone(),
                spec: self.spec.clone(),
                options: self.options.clone(),
                marker: AtomicU64::new(0),
            })),
            (state, _) => Err(EnvError::Unavailable(format!(
                "the environment is {state}, not running"
            ))),
        }
    }
}

/// Runs a session's commands inside its container.
struct DockerExecutor {
    daemon: Arc<dyn Daemon>,
    container: String,
    spec: EnvSpec,
    options: DockerOptions,
    marker: AtomicU64,
}

/// How a run of an exec ended.
enum Ended {
    Done(std::result::Result<(), DockerError>),
    TimedOut,
    Cancelled,
}

/// The exec that kills every process of one run. The run's processes all carry `SESHAT_EXEC=<marker>` in their environment
/// (children inherit it), so none escapes by forking; it needs `sh`, `tr`, `grep` and `kill` in the image.
#[must_use]
pub fn kill_request(marker: &str) -> ExecRequest {
    let script = format!(
        "for p in /proc/[0-9]*; do if tr '\\0' '\\n' < \"$p/environ\" 2>/dev/null | grep -q '^SESHAT_EXEC={marker}$'; then kill -KILL \"${{p#/proc/}}\" 2>/dev/null; fi; done"
    );
    ExecRequest {
        cmd: vec!["sh".to_owned(), "-c".to_owned(), script],
        ..ExecRequest::default()
    }
}

impl DockerExecutor {
    async fn kill(&self, marker: &str) -> bool {
        let Ok(exec) = self.daemon.exec_create(&self.container, kill_request(marker)).await else {
            return false;
        };
        let mut ignore = |_: Stream, _: &[u8]| {};
        self.daemon.exec_run(&exec, None, &mut ignore).await.is_ok()
    }

    /// Dropping the stream does not stop the process. When it cannot be killed the container is stopped, so that nothing keeps
    /// running unseen; the manager starts it again on the next command.
    async fn kill_or_stop(&self, marker: &str) {
        if !self.kill(marker).await {
            let _ = tokio::time::timeout(Duration::from_secs(10), self.daemon.stop(&self.container)).await;
        }
    }

    async fn run(
        &self,
        command: &ProcessCommand,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<ProcessOutput> {
        let tool = |what: String| CoreError::new(ErrorKind::Tool, what);
        let marker = format!(
            "{}-{}",
            short(&self.container),
            self.marker.fetch_add(1, Ordering::Relaxed)
        );
        let mut request = exec_request(&self.spec, command, &self.options);
        request.env.push(format!("SESHAT_EXEC={marker}"));
        let exec = self
            .daemon
            .exec_create(&self.container, request)
            .await
            .map_err(|error| tool(format!("the container refused the command: {error}")))?;

        let limit = command.byte_limit();
        let (mut out, mut err) = (Capture::new(limit), Capture::new(limit));
        let sink = command.output_sink().cloned();
        let stdin = command.input().map(<[u8]>::to_vec);
        let ended = {
            let mut on_output = |stream: Stream, bytes: &[u8]| {
                if let Some(sink) = &sink {
                    sink.send(stream, bytes);
                }
                match stream {
                    Stream::Stdout => out.push(bytes),
                    Stream::Stderr => err.push(bytes),
                    _ => {}
                }
            };
            tokio::select! {
                result = self.daemon.exec_run(&exec, stdin, &mut on_output) => Ended::Done(result),
                () = tokio::time::sleep(command.time_limit()) => Ended::TimedOut,
                () = cancel.cancelled() => Ended::Cancelled,
            }
        };

        let outcome = match ended {
            Ended::Done(Err(error)) => {
                return Err(tool(format!("the command could not be run in the container: {error}")));
            }
            Ended::Done(Ok(())) => {
                let status = self
                    .daemon
                    .exec_status(&exec)
                    .await
                    .map_err(|error| tool(format!("the container did not report the exit: {error}")))?;
                Outcome::Exited {
                    code: status.exit_code.and_then(|code| i32::try_from(code).ok()),
                }
            }
            Ended::TimedOut => {
                self.kill_or_stop(&marker).await;
                Outcome::TimedOut
            }
            Ended::Cancelled => {
                self.kill_or_stop(&marker).await;
                return Err(CoreError::cancelled());
            }
        };
        let (stdout, stdout_omitted) = out.into_text();
        let (stderr, stderr_omitted) = err.into_text();
        let mut output = ProcessOutput::new(outcome, stdout, stderr);
        output.stdout_omitted = stdout_omitted;
        output.stderr_omitted = stderr_omitted;
        Ok(output)
    }
}

impl Executor for DockerExecutor {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(self.run(command, cancel))
    }

    fn in_guest(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    //! What the integration tests cannot reach: the proxy of a running environment ending by itself.

    use std::collections::{BTreeMap, HashMap};
    use std::net::IpAddr;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::{
        Daemon, DaemonInfo, DockerEnvironment, DockerError, DockerFuture, DockerOptions, Enforcement, ExecRequest,
        ExecStatus, Inner, IsolationClass, Level, NetworkInfo,
    };
    use bollard::models::ContainerCreateBody;
    use seshat_env_api::{EnvOwner, EnvSpec, EnvState, Environment as _, Mount, NetworkPolicy, Persistence, Resources};

    /// A daemon that accepts everything and remembers which containers it was told to stop.
    #[derive(Default)]
    struct Quiet {
        stopped: Mutex<Vec<String>>,
    }

    macro_rules! ok {
        ($value:expr) => {
            Box::pin(async move { Ok($value) })
        };
    }

    impl Daemon for Quiet {
        fn probe(&self) -> DockerFuture<'_, DaemonInfo> {
            ok!(DaemonInfo::default())
        }
        fn create<'a>(&'a self, _: &'a str, _: ContainerCreateBody) -> DockerFuture<'a, String> {
            ok!("c1".to_owned())
        }
        fn start<'a>(&'a self, _: &'a str) -> DockerFuture<'a, ()> {
            ok!(())
        }
        fn stop<'a>(&'a self, id: &'a str) -> DockerFuture<'a, ()> {
            Box::pin(async move {
                self.stopped.lock().unwrap().push(id.to_owned());
                Ok(())
            })
        }
        fn remove<'a>(&'a self, _: &'a str) -> DockerFuture<'a, ()> {
            ok!(())
        }
        fn list_by_label<'a>(&'a self, _: &'a str) -> DockerFuture<'a, Vec<String>> {
            ok!(Vec::new())
        }
        fn create_network<'a>(&'a self, _: &'a str, _: HashMap<String, String>) -> DockerFuture<'a, NetworkInfo> {
            ok!(NetworkInfo {
                id: "n1".to_owned(),
                gateway: Some(IpAddr::from([127, 0, 0, 1])),
            })
        }
        fn network_gateway<'a>(&'a self, _: &'a str) -> DockerFuture<'a, Option<IpAddr>> {
            ok!(Some(IpAddr::from([127, 0, 0, 1])))
        }
        fn remove_network<'a>(&'a self, _: &'a str) -> DockerFuture<'a, ()> {
            ok!(())
        }
        fn list_networks_by_label<'a>(&'a self, _: &'a str) -> DockerFuture<'a, Vec<String>> {
            ok!(Vec::new())
        }
        fn create_volume<'a>(&'a self, _: &'a str, _: HashMap<String, String>) -> DockerFuture<'a, ()> {
            ok!(())
        }
        fn list_volumes_by_label<'a>(&'a self, _: &'a str) -> DockerFuture<'a, Vec<String>> {
            ok!(Vec::new())
        }
        fn remove_volume<'a>(&'a self, _: &'a str) -> DockerFuture<'a, ()> {
            ok!(())
        }
        fn exec_create<'a>(&'a self, _: &'a str, _: ExecRequest) -> DockerFuture<'a, String> {
            Box::pin(async { Err(DockerError("no exec".to_owned())) })
        }
        fn exec_run<'a>(
            &'a self,
            _: &'a str,
            _: Option<Vec<u8>>,
            _: &'a mut (dyn FnMut(seshat_tools_process::process::Stream, &[u8]) + Send),
        ) -> DockerFuture<'a, ()> {
            ok!(())
        }
        fn exec_status<'a>(&'a self, _: &'a str) -> DockerFuture<'a, ExecStatus> {
            ok!(ExecStatus::default())
        }
    }

    #[tokio::test]
    async fn a_proxy_that_ends_under_a_running_environment_stops_the_container_and_breaks_it() {
        let daemon = Arc::new(Quiet::default());
        let env = DockerEnvironment {
            id: "seshat-test".to_owned(),
            spec: EnvSpec {
                owner: EnvOwner {
                    session: "s1".into(),
                    role: None,
                    team: None,
                },
                profile: None,
                image: Some("example.test/box@sha256:00".into()),
                workspace: Mount {
                    host: PathBuf::from("/srv/project"),
                    guest: "/work".into(),
                    writable: true,
                },
                mounts: Vec::new(),
                volumes: Vec::new(),
                resources: Resources::default(),
                network: NetworkPolicy::AllowHosts(vec!["crates.io".into()]),
                persistence: Persistence::Session,
                labels: BTreeMap::new(),
                ttl: None,
            },
            options: DockerOptions::new("host-a"),
            daemon: Arc::clone(&daemon) as Arc<dyn Daemon>,
            live: super::Live::default(),
            enforcement: Enforcement {
                class: IsolationClass::Container,
                filesystem: Level::Enforced,
                network: Level::Enforced,
                pids: Level::Enforced,
                memory: Level::Enforced,
                cpu: Level::Enforced,
                disk: Level::Unsupported,
                reasons: Vec::new(),
            },
            inner: Arc::new(Mutex::new(Inner {
                state: EnvState::Created,
                container: None,
                network: None,
                proxy: None,
                proxy_port: None,
            })),
        };
        env.start_inner().await.unwrap();
        assert_eq!(env.state(), EnvState::Running);
        // The proxy dies by itself (not through a stop of the environment).
        env.inner.lock().unwrap().proxy.as_ref().unwrap().stop();
        for _ in 0..100 {
            if env.state() == EnvState::Broken {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            env.state(),
            EnvState::Broken,
            "the environment does not carry on without its door"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            *daemon.stopped.lock().unwrap(),
            ["c1"],
            "the container was stopped, not left on an open network"
        );
        assert!(env.executor().is_err());
    }
}
