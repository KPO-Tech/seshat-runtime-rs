//! The micro-VM place (phase 31, E10): an environment that runs a session's commands inside a micro virtual machine, with a
//! kernel of its own. It is what code that is not trusted needs: a container shares the host's kernel, this does not.
//!
//! The program that runs the machines is reached through [`Vmm`]; [`MsbCli`] drives Microsandbox's `msb`. Commands run as
//! `msb exec` (the existing seam, [`Executor`], so no tool changes), the workspace and the declared mounts are shared in,
//! named volumes outlive the machine, and a machine a crash left behind is found by its labels.
//!
//! A list of allowed hosts is the program's own network rules: a closed network with one `allow` rule per host (tried: a
//! host not on the list does not even resolve). What is not here, and is said so instead of weakened: a limit on processes or
//! disk, pause and restore points. Whether the machine can boot a VM at all (KVM,
//! Hypervisor.framework, the Windows Hypervisor Platform) is known only at the first start; a start that fails breaks the
//! environment and refuses the turn, it never falls back to a weaker place.

mod cli;
pub mod install;
mod vmm;

use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use cli::{MsbCli, PROGRAM_ENV, create_args};
use seshat_env_api::{
    BackendKind, Capabilities, Enforcement, EnvBackend, EnvError, EnvFuture, EnvSpec, EnvState, Environment,
    IsolationClass, Level, NetworkPolicy, NetworkSupport, ProtectedPlaces, Result,
};
use seshat_tools_process::process::{ExecFuture, Executor, HostExecutor, Outcome, ProcessCommand};
use tokio_util::sync::CancellationToken;
pub use vmm::{VmError, VmFuture, VmSpec, Vmm, VmmInfo};

/// The label every machine this host makes carries.
pub const LABEL_MANAGED: &str = "seshat.managed";
/// The label that holds the host's stable instance name.
pub const LABEL_INSTANCE: &str = "seshat.instance";
/// The label that names the session that owns the machine.
pub const LABEL_SESSION: &str = "seshat.session";

/// A grace the program gets after the time limit it was given itself, before the host kills its client.
const GRACE: Duration = Duration::from_secs(10);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unavailable(error: &VmError) -> EnvError {
    EnvError::Unavailable(format!("the micro-VM program said: {error}"))
}

/// What a host chooses for this place.
#[derive(Clone, Debug)]
pub struct MicroVmOptions {
    /// The host's stable name, put on every machine so that another host never meets them.
    pub instance: String,
    /// The user the commands run as, when the image has not chosen one.
    pub user: Option<String>,
    /// The program that runs the commands (`msb`, or its path).
    pub program: OsString,
    /// The program's own folder of state (`MSB_HOME`), when it is not the person's default one.
    pub home: Option<OsString>,
}

impl MicroVmOptions {
    /// Options for the host named `instance`.
    #[must_use]
    pub fn new(instance: impl Into<String>) -> Self {
        Self {
            instance: instance.into(),
            user: None,
            program: "msb".into(),
            home: None,
        }
    }
}

/// What this place can do, from what the program reported. Pure, so that each way of being unavailable is tested.
#[must_use]
pub fn capabilities_of(probe: &std::result::Result<VmmInfo, String>) -> Capabilities {
    let (available, reasons) = match probe {
        Err(why) => (Err(format!("no micro-VM program answered: {why}")), Vec::new()),
        Ok(info) => (
            Ok(()),
            vec![format!(
                "the program answered ({}); whether this machine can boot a VM is known only at the first start",
                info.version
            )],
        ),
    };
    Capabilities {
        class: IsolationClass::MicroVm,
        available,
        network: NetworkSupport::AllowList,
        mounts: true,
        volumes: true,
        pids: Level::Unsupported,
        memory: Level::Enforced,
        cpu: Level::Enforced,
        disk: Level::Unsupported,
        pause: false,
        snapshot: false,
        reasons,
    }
}

/// The virtual cpus a share of cores asks for: whole ones, rounded up, at least one.
fn cpus_for(millis: u32) -> u8 {
    u8::try_from(millis.div_ceil(1000).max(1)).unwrap_or(u8::MAX)
}

/// A path that can be written in the program's `SOURCE:DEST` form: no `:` in it, but the drive letter of a Windows path.
fn path_ok(path: &str) -> bool {
    let rest = match path.as_bytes() {
        [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic() => &path[2..],
        _ => path,
    };
    !rest.contains(':') && !rest.contains('\0') && !rest.trim().is_empty()
}

/// The program's network rules for a list of allowed hosts: `host`, `host:port` and `*.domain` (the subdomains, not the
/// domain itself, as the container place's proxy does). An address, a bare `*` and anything that is not a name are refused,
/// never widened into something else.
///
/// # Errors
/// [`EnvError::InvalidSpec`] for an entry that cannot be written as a rule.
pub fn allow_rules(hosts: &[String]) -> Result<Vec<String>> {
    let bad =
        |entry: &str, why: &str| EnvError::InvalidSpec(format!("`{entry}` cannot be allowed in a micro-VM: {why}"));
    let label_ok = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    hosts
        .iter()
        .map(|entry| {
            let lower = entry.trim().to_ascii_lowercase();
            let (name, port) = match lower.rsplit_once(':') {
                Some((name, port)) => match port.parse::<u16>() {
                    Ok(port) if port > 0 => (name, Some(port)),
                    _ => return Err(bad(entry, "the port is not a number")),
                },
                None => (lower.as_str(), None),
            };
            let (wild, domain) = match name.strip_prefix("*.") {
                Some(rest) => (true, rest),
                None => (false, name),
            };
            let labels: Vec<&str> = domain.split('.').collect();
            if domain.is_empty() || !labels.iter().all(|label| label_ok(label)) {
                return Err(bad(entry, "it is not a host name"));
            }
            if labels.iter().all(|label| label.bytes().all(|b| b.is_ascii_digit())) {
                return Err(bad(entry, "an address is not a name"));
            }
            if wild && labels.len() < 2 {
                return Err(bad(entry, "a wildcard needs a domain of two labels at least"));
            }
            let target = match (wild, labels.len()) {
                (true, _) => format!("*.{domain}"),
                (false, 1) => format!("domain={domain}"),
                (false, _) => domain.to_owned(),
            };
            Ok(match port {
                Some(port) => format!("allow@{target}:tcp:{port}"),
                None => format!("allow@{target}"),
            })
        })
        .collect()
}

/// The machine of `spec`, as the program is asked for it.
///
/// # Errors
/// [`EnvError::InvalidSpec`] when the specification has no image or a path cannot be written.
pub fn vm_spec(spec: &EnvSpec, name: &str, options: &MicroVmOptions) -> Result<VmSpec> {
    let image = spec
        .image
        .as_deref()
        .map(str::trim)
        .filter(|image| !image.is_empty())
        .ok_or_else(|| EnvError::InvalidSpec("a micro-VM needs an image".to_owned()))?;
    let mut shared = Vec::new();
    for mount in spec.all_mounts() {
        let host = mount.host.to_string_lossy().into_owned();
        if !path_ok(&host) || !path_ok(&mount.guest) {
            return Err(EnvError::InvalidSpec(format!(
                "`{host}` or `{}` cannot be shared into a micro-VM (a `:` in a path)",
                mount.guest
            )));
        }
        shared.push((host, mount.guest.clone(), mount.writable));
    }
    let volumes = spec
        .volumes
        .iter()
        .map(|volume| {
            (
                format!("seshat-{}-{}", options.instance, volume.name),
                volume.guest.clone(),
                volume.writable,
            )
        })
        .collect();
    Ok(VmSpec {
        name: name.to_owned(),
        image: image.to_owned(),
        cpus: spec.resources.cpu_millis.map(cpus_for),
        memory_mb: spec.resources.memory_mb,
        shared,
        volumes,
        labels: vec![
            (LABEL_MANAGED.to_owned(), "true".to_owned()),
            (LABEL_INSTANCE.to_owned(), options.instance.clone()),
            (LABEL_SESSION.to_owned(), spec.owner.session.clone()),
        ],
        no_network: matches!(spec.network, NetworkPolicy::Deny),
        allow: match &spec.network {
            NetworkPolicy::AllowHosts(hosts) => allow_rules(hosts)?,
            _ => Vec::new(),
        },
        user: options.user.clone(),
    })
}

/// The arguments of `msb exec` that run `command` inside the machine `name` of `spec`.
#[must_use]
pub fn exec_args(spec: &EnvSpec, name: &str, command: &ProcessCommand) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["exec".into(), "--no-tty".into(), "--quiet".into()];
    args.push("--workdir".into());
    args.push(guest_path(spec, command.working_dir()).into());
    for (key, value) in command.explicit_environment() {
        let mut pair = key.clone();
        pair.push("=");
        pair.push(value);
        args.push("--env".into());
        args.push(pair);
    }
    args.push("--timeout".into());
    args.push(format!("{}s", command.time_limit().as_secs().max(1)).into());
    if command.input().is_none() && command.input_stream().is_none() {
        args.push("--no-stdin".into());
    }
    args.push(name.into());
    args.push("--".into());
    args.push(command.program().to_owned());
    args.extend(command.arguments().iter().cloned());
    args
}

/// Where a path of the host appears inside: through the mount that holds it, the longest one first. A path that no mount
/// holds is the workspace itself, since a command always starts there.
#[must_use]
pub fn guest_path(spec: &EnvSpec, host: &std::path::Path) -> String {
    let mut best: Option<(&seshat_env_api::Mount, usize)> = None;
    for mount in spec.all_mounts() {
        if host.starts_with(&mount.host) {
            let depth = mount.host.components().count();
            if best.is_none_or(|(_, deepest)| depth > deepest) {
                best = Some((mount, depth));
            }
        }
    }
    let Some((mount, _)) = best else {
        return spec.workspace.guest.clone();
    };
    let mut guest = mount.guest.trim_end_matches('/').to_owned();
    if let Ok(rest) = host.strip_prefix(&mount.host) {
        for part in rest.components() {
            guest.push('/');
            guest.push_str(&part.as_os_str().to_string_lossy());
        }
    }
    if guest.is_empty() { "/".to_owned() } else { guest }
}

/// A name a machine may carry: letters, digits and `-`, cut short.
fn short(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(24)
        .collect()
}

/// The machines a backend holds, shared with its environments so that the listing of leftovers knows which are alive.
type Live = Arc<Mutex<HashSet<String>>>;

/// The micro-VM place: it makes environments that each own one machine.
pub struct MicroVmBackend {
    vmm: Arc<dyn Vmm>,
    options: MicroVmOptions,
    protected: ProtectedPlaces,
    capabilities: Capabilities,
    live: Live,
    counter: AtomicU64,
    runner: Arc<dyn Executor>,
}

impl std::fmt::Debug for MicroVmBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicroVmBackend")
            .field("available", &self.capabilities.available)
            .finish_non_exhaustive()
    }
}

impl MicroVmBackend {
    /// Probes `vmm` and makes the place. It is always made: with no program it says so in its capabilities, and every
    /// environment it is asked for is refused with that reason.
    pub async fn probe(vmm: Arc<dyn Vmm>, options: MicroVmOptions, protected: ProtectedPlaces) -> Self {
        let probe = vmm.probe().await.map_err(|error| error.to_string());
        let capabilities = capabilities_of(&probe);
        Self::with_capabilities(vmm, options, protected, capabilities)
    }

    /// A place with the capabilities given: for a host that probed already, and for tests.
    #[must_use]
    pub fn with_capabilities(
        vmm: Arc<dyn Vmm>,
        options: MicroVmOptions,
        protected: ProtectedPlaces,
        capabilities: Capabilities,
    ) -> Self {
        Self {
            vmm,
            options,
            protected,
            capabilities,
            live: Live::default(),
            counter: AtomicU64::new(0),
            runner: Arc::new(HostExecutor),
        }
    }

    /// Runs the `msb exec` clients through `runner` instead of as processes of the host: for tests.
    #[must_use]
    pub fn with_runner(mut self, runner: Arc<dyn Executor>) -> Self {
        self.runner = runner;
        self
    }

    /// The machines this host made (by label) that no environment of this place holds: what a crash left behind. Listed,
    /// never removed by the place itself.
    async fn find_leftovers(&self) -> Result<Vec<String>> {
        let label = format!("{LABEL_INSTANCE}={}", self.options.instance);
        let mut names = self
            .vmm
            .list_by_label(&label)
            .await
            .map_err(|error| unavailable(&error))?;
        names.retain(|name| !locked(&self.live).contains(name));
        Ok(names)
    }

    /// Removes the leftovers, and returns their names.
    ///
    /// # Errors
    /// [`EnvError::Unavailable`] when the program cannot be reached or refuses.
    pub async fn clean_leftovers(&self) -> Result<Vec<String>> {
        let names = self.find_leftovers().await?;
        for name in &names {
            self.vmm.remove(name).await.map_err(|error| unavailable(&error))?;
        }
        Ok(names)
    }
}

impl EnvBackend for MicroVmBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::MicroVm
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }

    fn leftovers(&self) -> EnvFuture<'_, Vec<String>> {
        Box::pin(self.find_leftovers())
    }

    fn create<'a>(&'a self, spec: &'a EnvSpec, _cancel: &'a CancellationToken) -> EnvFuture<'a, Arc<dyn Environment>> {
        Box::pin(async move {
            spec.check(&self.capabilities, &self.protected)?;
            let number = self.counter.fetch_add(1, Ordering::Relaxed);
            let id = format!(
                "seshat-vm-{}-{}-{number}",
                short(&self.options.instance),
                short(&spec.owner.session)
            );
            // The shape of the machine is checked now, so that a specification that cannot be made is refused here and not at
            // the first command.
            let vm = vm_spec(spec, &id, &self.options)?;
            let enforcement = Enforcement {
                class: IsolationClass::MicroVm,
                filesystem: Level::Enforced,
                network: if matches!(spec.network, NetworkPolicy::Inherit) {
                    Level::Unsupported
                } else {
                    Level::Enforced
                },
                pids: Level::Unsupported,
                memory: Level::Enforced,
                cpu: Level::Enforced,
                disk: Level::Unsupported,
                reasons: self.capabilities.reasons.clone(),
            };
            let env: Arc<dyn Environment> = Arc::new(MicroVmEnvironment {
                id,
                spec: spec.clone(),
                vm,
                vmm: Arc::clone(&self.vmm),
                live: Arc::clone(&self.live),
                program: self.options.program.clone(),
                home: self.options.home.clone(),
                runner: Arc::clone(&self.runner),
                enforcement,
                inner: Mutex::new(Inner {
                    state: EnvState::Created,
                    made: false,
                }),
            });
            Ok(env)
        })
    }
}

struct Inner {
    state: EnvState,
    /// Whether the machine exists (made at the first start).
    made: bool,
}

/// One session's machine.
struct MicroVmEnvironment {
    id: String,
    spec: EnvSpec,
    vm: VmSpec,
    vmm: Arc<dyn Vmm>,
    live: Live,
    program: OsString,
    home: Option<OsString>,
    runner: Arc<dyn Executor>,
    enforcement: Enforcement,
    inner: Mutex<Inner>,
}

impl MicroVmEnvironment {
    fn go(&self, to: EnvState) -> Result<()> {
        let mut inner = locked(&self.inner);
        inner.state = inner.state.become_(to)?;
        Ok(())
    }

    async fn start_inner(&self) -> Result<()> {
        let (from, made) = {
            let inner = locked(&self.inner);
            (inner.state, inner.made)
        };
        if !from.can_become(EnvState::Running) {
            return Err(EnvError::IllegalTransition {
                from,
                to: EnvState::Running,
            });
        }
        let result = if made {
            self.vmm.start(&self.id).await
        } else {
            // Named before it is made: a machine half made is still found and removed.
            locked(&self.live).insert(self.id.clone());
            self.vmm.create(&self.vm).await
        };
        match result {
            Ok(()) => {
                locked(&self.inner).made = true;
                self.go(EnvState::Running)
            }
            Err(error) => {
                // A machine that cannot start is of no use: it is not left behind.
                let _ = self.vmm.remove(&self.id).await;
                locked(&self.live).remove(&self.id);
                locked(&self.inner).made = false;
                let _ = self.go(EnvState::Broken);
                Err(unavailable(&error))
            }
        }
    }
}

impl Environment for MicroVmEnvironment {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> BackendKind {
        BackendKind::MicroVm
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
            if locked(&self.inner).made {
                self.vmm.stop(&self.id).await.map_err(|error| unavailable(&error))?;
            }
            self.go(EnvState::Stopped)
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
            if locked(&self.inner).made {
                self.vmm.remove(&self.id).await.map_err(|error| unavailable(&error))?;
                locked(&self.live).remove(&self.id);
                locked(&self.inner).made = false;
            }
            self.go(EnvState::Deleted)
        })
    }

    fn executor(&self) -> Result<Arc<dyn Executor>> {
        let state = self.state();
        if state != EnvState::Running {
            return Err(EnvError::Unavailable(format!(
                "the environment is {state}, not running"
            )));
        }
        Ok(Arc::new(MicroVmExecutor {
            spec: self.spec.clone(),
            name: self.id.clone(),
            program: self.program.clone(),
            home: self.home.clone(),
            runner: Arc::clone(&self.runner),
        }))
    }
}

/// Runs a session's commands inside its machine, as `msb exec`.
struct MicroVmExecutor {
    spec: EnvSpec,
    name: String,
    program: OsString,
    home: Option<OsString>,
    runner: Arc<dyn Executor>,
}

impl Executor for MicroVmExecutor {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        let mut client = ProcessCommand::new(&self.program, ".")
            .args(exec_args(&self.spec, &self.name, command))
            .inherit_env(cli::inherited())
            // The program ends the command itself at its limit; the client is killed only if that does not happen.
            .timeout(command.time_limit() + GRACE)
            .output_limit(command.byte_limit());
        if let Some(home) = &self.home {
            client = client.env("MSB_HOME", home);
        }
        if let Some(input) = command.input() {
            client = client.stdin(input.to_vec());
        }
        if let Some(channel) = command.input_stream() {
            client = client.input_channel(channel.clone());
        }
        if let Some(sink) = command.output_sink() {
            client = client.on_output(sink.clone());
        }
        Box::pin(async move {
            let mut out = self.runner.execute(&client, cancel).await?;
            // The program ends a command that ran past its limit with an error and exit code 1: the agent is told it timed out,
            // as on every other place.
            if out.outcome == (Outcome::Exited { code: Some(1) }) && out.stderr.contains("exec timed out") {
                out.outcome = Outcome::TimedOut;
            }
            Ok(out)
        })
    }

    fn in_guest(&self) -> bool {
        true
    }
}
