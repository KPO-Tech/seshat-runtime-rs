//! The sandbox the shells run in, when the person asked for one.
//!
//! The settings say whether and how; [`Host::sandbox_apply`] starts it and replaces the shells and jobs later turns use.
//! A sandbox that was asked for and is not running refuses the turn: commands must not run unconfined when confinement
//! was asked for.

pub(crate) mod sandbox_folder;
pub(crate) mod sandbox_limits;
pub(crate) mod sandbox_prepare;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use seshat_agent_sandbox::{Level, Profile, Sandbox, SandboxConfig, Sandboxes};
use seshat_tools_process::jobs::{ExecutorStart, JobLimits, Jobs};
use seshat_tools_process::process::{Executor, HostExecutor};

use crate::host::Host;
use crate::project::language::ProjectServers;
use crate::sandbox::sandbox_prepare::{Folders, PreparedFirst, Sidecar};
use crate::util::invalid;

const SANDBOX: &str = "sandbox";
/// The most commands of the conversations that run at once, each in a session of the sandbox.
const SESSIONS: usize = 4;

/// Whether this build has a sandbox backend the host can start.
///
/// Windows' `project` profile and Linux's Landlock and seccomp backend (ADR 0015) are implemented by the sidecar; macOS
/// has none yet. The gate is deliberately compile-time; keep it in step with `confinement.rs`: a platform that reports
/// `none` must not enable or start the sandbox here. That a Linux kernel really enforces Landlock is not known at
/// compile time: an app asks the sidecar (`seshat-sandboxd probe`) before it enables the sandbox.
#[must_use]
pub const fn sandbox_supported() -> bool {
    cfg!(any(windows, target_os = "linux"))
}

/// The sandbox settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
// The settings as they are stored: each flag is a separate choice of the person's, not a state to fold into an enum.
#[allow(clippy::struct_excessive_bools)]
pub struct SandboxSettings {
    /// Whether the shells run in a sandbox.
    #[serde(default)]
    pub enabled: bool,
    /// The sandbox sidecar program.
    #[serde(default)]
    pub program: Option<PathBuf>,
    /// Refuse to run unless the sandbox confines fully (otherwise a degraded one is accepted).
    #[serde(default)]
    pub require_full: bool,
    /// Whether commands may use the network.
    #[serde(default)]
    pub allow_network: bool,
    /// The project profile, with the capability it needs (Windows).
    #[serde(default)]
    pub capability_sid: Option<String>,
    /// Folders kept unreadable, for the sandbox and for the file tools of new sessions.
    #[serde(default)]
    pub deny_read: Vec<PathBuf>,
    /// Whether the person turned the sandbox on or off themselves: until they do, an app that ships the sandbox turns
    /// it on ([`Host::sandbox_prepare`]).
    #[serde(default)]
    pub decided: bool,
    /// Whether the person changed the list of folders kept unreadable: until they do, the app's defaults fill it.
    #[serde(default)]
    pub deny_read_set: bool,
    /// The folders this app repaired so that the sandbox can work in them (23.1): what an undo may touch.
    #[serde(default)]
    pub repaired: Vec<PathBuf>,
}

/// How long `protect` or `unprotect` may take: a first protection walks every file below a folder (a browser profile
/// can hold many), later ones find it done.
const PROTECT_LIMIT: std::time::Duration = std::time::Duration::from_mins(3);

/// What a command should not read on this machine (ADR-0002 of the sandbox, rule 4): the credentials of the usual
/// tools, the browsers' profiles, and the app's own sensitive files, named one by one because the sessions' workspaces
/// live in the same folder and a refusal on the folder would reach what a command makes there.
#[must_use]
pub fn default_deny_read(
    home: Option<&Path>,
    local_app_data: Option<&Path>,
    app_data: Option<&Path>,
    data_dir: &Path,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = home {
        for name in [
            ".ssh",
            ".gnupg",
            ".aws",
            ".azure",
            ".kube",
            ".docker",
            ".config/gh",
            ".git-credentials",
            ".npmrc",
            // Cargo's registry tokens: commands read the rest of `.cargo` to build offline (23.7).
            ".cargo/credentials.toml",
            ".cargo/credentials",
        ] {
            paths.push(home.join(name));
        }
        if cfg!(target_os = "linux") {
            // The browsers' profiles (their own folders, and those of the Snap and Flatpak builds), the keyrings and
            // the cloud tools' credentials.
            for name in [
                ".config/google-chrome",
                ".config/chromium",
                ".config/microsoft-edge",
                ".config/BraveSoftware",
                ".config/vivaldi",
                ".mozilla",
                "snap/chromium/common/chromium",
                "snap/firefox/common/.mozilla",
                ".var/app",
                ".local/share/keyrings",
                ".config/gcloud",
                ".config/rclone",
            ] {
                paths.push(home.join(name));
            }
        }
    }
    if let Some(local) = local_app_data {
        for profile in [
            "Google/Chrome/User Data",
            "Microsoft/Edge/User Data",
            "BraveSoftware/Brave-Browser/User Data",
        ] {
            paths.push(local.join(profile));
        }
    }
    if let Some(roaming) = app_data {
        paths.push(roaming.join("Mozilla/Firefox/Profiles"));
    }
    for name in [
        "sessions.db",
        "sessions.db-wal",
        "sessions.db-shm",
        "secrets.json",
        "chatgpt.json",
    ] {
        paths.push(data_dir.join(name));
    }
    // One separator throughout, as the sidecar and the page show them.
    paths
        .into_iter()
        .map(|path| PathBuf::from(path.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR)))
        .collect()
}

/// A SID no account has, in the form the sandbox's `project` profile parses (`S-1-5-21-` and four numbers).
fn new_capability_sid() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        // `RandomState` is seeded from the operating system's randomness.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u8(0);
        // Four bytes of the hash: the SID's sub-authorities are 32-bit.
        let [a, b, c, d, ..] = hasher.finish().to_le_bytes();
        u32::from_le_bytes([a, b, c, d])
    };
    format!("S-1-5-21-{}-{}-{}-{}", part(), part(), part(), part())
}

/// Paths of `from` that `kept` does not name (the case of letters ignored, as on Windows).
fn left_out(from: &[PathBuf], kept: &[PathBuf]) -> Vec<PathBuf> {
    let key = |path: &PathBuf| path.to_string_lossy().to_lowercase();
    from.iter()
        .filter(|path| !kept.iter().any(|other| key(other) == key(path)))
        .cloned()
        .collect()
}

/// What [`Host::sandbox_apply`] came to.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SandboxStatus {
    /// Whether the shells now run in a sandbox.
    pub running: bool,
    /// How well it confines (`Full`, `Degraded`), when running.
    pub level: Option<String>,
}

/// Runs `program <verb> <sid> <paths>...` and says what went wrong in the sidecar's own words.
pub(crate) async fn run_sidecar(
    program: &Path,
    verb: &str,
    sid: &str,
    paths: &[PathBuf],
) -> seshat_core_types::Result<()> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg(verb)
        .arg(sid)
        .args(paths)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    // No console window flashing up on Windows.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = tokio::time::timeout(PROTECT_LIMIT, command.output())
        .await
        .map_err(|_| invalid(format!("the sandbox did not finish `{verb}` in time")))?
        .map_err(|e| invalid(format!("the sandbox program could not run: {e}")))?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr);
    let message = message
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("it failed")
        .trim();
    Err(invalid(format!(
        "the sandbox could not `{verb}`: {}",
        message.trim_start_matches("seshat-sandboxd: ")
    )))
}

/// The shells of later turns: the host's, or the sandbox's, with their background jobs and the language servers
/// (14.10g3b), which start as the jobs do.
pub(crate) struct Shells {
    pub(crate) executor: Option<Arc<dyn Executor>>,
    pub(crate) jobs: Jobs,
    /// Where a live process (a language server) starts: the host, or a sandbox session of its own.
    pub(crate) start: ExecutorStart,
    pub(crate) servers: ProjectServers,
}

impl Shells {
    pub(crate) fn on_host() -> Self {
        let start: ExecutorStart = Arc::new(|| {
            Box::pin(async {
                let host: Arc<dyn Executor> = Arc::new(HostExecutor);
                Ok(host)
            })
        });
        Self {
            executor: None,
            jobs: Jobs::on_host(JobLimits::default()),
            start,
            servers: ProjectServers::default(),
        }
    }
}

/// pnpm's lock folder in the person's local profile `local`, when pnpm is there to use it: `found` on `PATH`, or the
/// folder an earlier run of it made.
fn pnpm_locks(local: Option<PathBuf>, found: bool) -> Option<PathBuf> {
    let locks = local?.join("pnpm-store-operation-locks");
    (found || locks.is_dir()).then_some(locks)
}

impl Host {
    /// Lets commands run pnpm in the Windows sandbox: when pnpm is on `PATH`, or has run here before, its lock folder in
    /// the person's local profile is prepared as the sandbox starts, and confined commands may write it (24.15).
    /// Elsewhere, nothing changes.
    #[must_use]
    pub fn with_detected_pnpm(mut self) -> Self {
        if cfg!(windows) {
            self.pnpm_locks = pnpm_locks(
                std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
                crate::util::program_path("pnpm").is_absolute(),
            );
        }
        self
    }

    /// The sandbox settings, as this platform can apply them: `enabled` is false where there is no sandbox backend, even
    /// when an older settings file left it on.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn sandbox_settings(&self) -> seshat_core_types::Result<SandboxSettings> {
        let mut settings: SandboxSettings = self.settings.get(SANDBOX)?.unwrap_or_default();
        if !sandbox_supported() {
            settings.enabled = false;
        }
        Ok(settings)
    }

    /// Changes the sandbox settings (they take effect at [`sandbox_apply`](Self::sandbox_apply)).
    ///
    /// # Errors
    /// The sandbox is on and has no program or no backend here, or the settings cannot be written.
    pub fn set_sandbox_settings(&self, settings: &SandboxSettings) -> seshat_core_types::Result<()> {
        if settings.enabled && !sandbox_supported() {
            return Err(invalid("the sandbox is not available on this platform yet"));
        }
        if settings.enabled && settings.program.is_none() {
            return Err(invalid("a sandbox needs its program"));
        }
        self.settings.set(SANDBOX, settings)
    }

    /// Sets up the sandbox an app ships with it: its `program`; on, unless the person turned it off; the folders kept
    /// unreadable, `default_deny_read` until the person changes the list; the network open to its commands (23.8c); and,
    /// on Windows, the identity of the `project` profile, made once and kept (taking a refusal back needs it). Returns
    /// the settings as saved; they take effect with [`sandbox_protect`](Self::sandbox_protect) then
    /// [`sandbox_apply`](Self::sandbox_apply).
    ///
    /// # Errors
    /// The settings cannot be read or written.
    pub fn sandbox_prepare(
        &self,
        program: PathBuf,
        default_deny_read: Vec<PathBuf>,
    ) -> seshat_core_types::Result<SandboxSettings> {
        let mut settings = self.sandbox_settings()?;
        settings.program = Some(program);
        if !settings.decided {
            settings.enabled = sandbox_supported();
        }
        if !settings.deny_read_set {
            settings.deny_read = default_deny_read;
        }
        // Open on every system, as on Windows, whose sandbox cannot close it. No page offers the choice: there is none
        // to keep.
        settings.allow_network = true;
        if cfg!(windows) && settings.capability_sid.is_none() {
            settings.capability_sid = Some(new_capability_sid());
        }
        self.set_sandbox_settings(&settings)?;
        Ok(settings)
    }

    /// Writes the refusals `after` needs on the disk and takes back those it no longer wants (all of them when the
    /// sandbox is off): `seshat-sandboxd protect` and `unprotect`, ahead of a session, because a first protection
    /// walks every file below a folder and a session's handshake is bounded. Nothing without a program or an identity.
    ///
    /// # Errors
    /// The sidecar could not protect a folder, or take a refusal back; it says which.
    pub async fn sandbox_protect(
        &self,
        before: &SandboxSettings,
        after: &SandboxSettings,
    ) -> seshat_core_types::Result<()> {
        let (Some(program), Some(sid)) = (after.program.as_ref(), after.capability_sid.as_ref()) else {
            return Ok(());
        };
        let wanted = if after.enabled {
            self.refused(&after.deny_read)
        } else {
            Vec::new()
        };
        let mut taken_back = left_out(&self.refused(&before.deny_read), &wanted);
        taken_back.extend(left_out(&self.refused(&after.deny_read), &wanted));
        taken_back.dedup();
        if !taken_back.is_empty() {
            run_sidecar(program, "unprotect", sid, &taken_back).await?;
        }
        if !wanted.is_empty() {
            run_sidecar(program, "protect", sid, &wanted).await?;
        }
        Ok(())
    }

    /// Protects the folders `after` keeps unreadable, then starts the sandbox
    /// ([`sandbox_protect`](Self::sandbox_protect), then [`sandbox_apply`](Self::sandbox_apply)), as one start a turn
    /// waits for: the start is counted from this call, before the returned future first runs, so a turn sent while an
    /// app starts its sandbox in the background waits for it instead of being refused.
    ///
    /// # Errors
    /// The future fails as `sandbox_protect` or `sandbox_apply` would.
    pub fn sandbox_start(
        self: &Arc<Self>,
        before: SandboxSettings,
        after: SandboxSettings,
    ) -> impl std::future::Future<Output = seshat_core_types::Result<SandboxStatus>> + Send + 'static {
        let held = Arc::clone(&self.sandbox_gate).try_lock_owned().ok();
        let host = Arc::clone(self);
        async move {
            let _start = match held {
                Some(guard) => guard,
                None => Arc::clone(&host.sandbox_gate).lock_owned().await,
            };
            host.sandbox_protect(&before, &after).await?;
            host.sandbox_apply().await
        }
    }

    /// Waits, at most `limit`, for a sandbox that is starting ([`sandbox_start`](Self::sandbox_start)).
    pub(crate) async fn sandbox_started(&self, limit: std::time::Duration) {
        let _ = tokio::time::timeout(limit, self.sandbox_gate.lock()).await;
    }

    /// What commands may not read: what the person's list says, and the host's own secret files, which it cannot
    /// take off.
    fn refused(&self, listed: &[PathBuf]) -> Vec<PathBuf> {
        let mut refused = listed.to_vec();
        refused.extend(left_out(&self.secret_files(), listed));
        refused
    }

    /// Starts the sandbox the settings describe, or goes back to the host's own shells when it is off.
    ///
    /// # Errors
    /// The sandbox was asked for and cannot start: the shells then stay as they were, and turns are refused until it
    /// does (see [`start_turn`](Self::start_turn)).
    pub async fn sandbox_apply(&self) -> seshat_core_types::Result<SandboxStatus> {
        let settings = self.sandbox_settings()?;
        let Some(program) = settings.program.clone().filter(|_| settings.enabled) else {
            // With no confinement, nothing stays written in the folders commands were given (23.6).
            let sidecar = settings.program.clone().map(|program| {
                Arc::new(Sidecar {
                    program,
                    capability_sid: settings.capability_sid.clone(),
                }) as Arc<dyn Folders>
            });
            self.preparations.use_sidecar(sidecar, false);
            self.preparations.release_all();
            *self.shells.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = crate::sandbox::Shells::on_host();
            self.envs.remove_backend(seshat_env_api::BackendKind::Confined);
            self.envs.set_default(seshat_env_api::BackendKind::Host);
            return Ok(SandboxStatus {
                running: false,
                level: None,
            });
        };
        let mut wanted = SandboxConfig::new(program)
            .require(if settings.require_full {
                Level::Full
            } else {
                Level::Degraded
            })
            .allow_network(settings.allow_network);
        if let Some(sid) = &settings.capability_sid {
            wanted = wanted.profile(Profile::Project {
                capability_sid: sid.clone(),
                deny_read: self.refused(&settings.deny_read),
            });
        } else if cfg!(target_os = "linux") {
            // Landlock has no identity to name: the `project` profile is the folders alone.
            wanted = wanted.profile(Profile::Project {
                capability_sid: String::new(),
                deny_read: self.refused(&settings.deny_read),
            });
        }
        let started = Sandbox::start(wanted.clone()).await?;
        let level = format!("{:?}", started.level());
        let (enforced, reasons) = (started.level(), started.degraded_reasons().to_vec());
        // Every command waits for its folder to be prepared, then runs in a session of its own (23.2).
        let preparations = Arc::clone(&self.preparations);
        let sidecar: Arc<dyn Folders> = Arc::new(Sidecar {
            program: wanted.program.clone(),
            capability_sid: settings.capability_sid.clone(),
        });
        // What an earlier run of the app marked for a grant, and no conversation holds now, is taken back.
        preparations.use_sidecar(Some(Arc::clone(&sidecar)), true);
        // Nothing marked stays in a folder refused since, and nothing there is marked from now on (24.10).
        preparations.keep_out(&self.refused(&settings.deny_read));
        preparations.release_unused(&self.states.writable());
        // pnpm locks its store in a folder of the person's profile that no variable moves (24.15).
        if cfg!(windows)
            && settings.capability_sid.is_some()
            && let Some(locks) = &self.pnpm_locks
        {
            preparations.tool(Arc::clone(&sidecar), locks);
        }
        let prepared_first = move |inner: Arc<dyn Executor>| -> Arc<dyn Executor> {
            Arc::new(PreparedFirst {
                inner,
                preparations: Arc::clone(&preparations),
                sidecar: Arc::clone(&sidecar),
            })
        };
        let commands = prepared_first(Arc::new(Sandboxes::new(started, SESSIONS)));
        // The confined place is the default while the sandbox runs; the shells keep the jobs and the servers (31.E3).
        self.envs
            .set_backend(Arc::new(seshat_env_confined::ConfinedBackend::new(
                Arc::clone(&commands),
                enforced,
                reasons,
            )));
        self.envs.set_default(seshat_env_api::BackendKind::Confined);
        // A sandbox session runs one command at a time: each background job gets its own.
        let start: ExecutorStart = Arc::new(move || {
            let (wanted, prepared_first) = (wanted.clone(), prepared_first.clone());
            Box::pin(async move { Ok(prepared_first(Arc::new(Sandbox::start(wanted).await?))) })
        });
        // The servers started outside the sandbox stop with the shells they belonged to.
        *self.shells.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Shells {
            executor: Some(commands),
            jobs: Jobs::new(Arc::clone(&start), JobLimits::default()),
            start,
            servers: ProjectServers::default(),
        };
        Ok(SandboxStatus {
            running: true,
            level: Some(level),
        })
    }

    /// The folders the sandbox has written to and not taken back: marked for its commands, now or by an earlier run.
    #[must_use]
    pub fn sandbox_marked(&self) -> Vec<PathBuf> {
        self.preparations.marked()
    }

    /// Whether the shells run in a sandbox now.
    #[must_use]
    pub fn sandbox_running(&self) -> bool {
        self.shells
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .executor
            .is_some()
    }

    /// Whether the sandbox is asked for but not running.
    pub(crate) fn sandbox_missing(&self) -> seshat_core_types::Result<bool> {
        let wanted = self.sandbox_settings()?.enabled;
        let running = self
            .shells
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .executor
            .is_some();
        Ok(wanted && !running)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use std::path::Path;

    use super::default_deny_read;

    #[test]
    fn the_defaults_keep_browsers_keyrings_and_cloud_credentials_unreadable_on_linux() {
        let paths = default_deny_read(Some(Path::new("/home/me")), None, None, Path::new("/data"));
        for expected in [
            "/home/me/.ssh",
            "/home/me/.config/google-chrome",
            "/home/me/.mozilla",
            "/home/me/snap/chromium/common/chromium",
            "/home/me/.local/share/keyrings",
            "/data/secrets.json",
        ] {
            assert!(
                paths.contains(&Path::new(expected).to_path_buf()),
                "{expected} is missing from {paths:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Host, ProviderConfig, ProviderKind};

    #[test]
    fn the_hosts_secret_files_are_refused_whatever_the_list_says() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path()).unwrap();
        let key = std::path::absolute(dir.path().join("secrets.key")).unwrap();
        assert!(host.refused(&[]).contains(&key));
        // Listed by the person too: once.
        let twice = host.refused(std::slice::from_ref(&key));
        assert_eq!(twice.iter().filter(|path| **path == key).count(), 1);
    }

    #[test]
    fn every_secret_the_host_may_keep_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path()).unwrap();
        let provider = ProviderConfig::new("mine", "Mine", ProviderKind::OpenAi, "https://example.invalid/v1");
        host.providers().upsert(provider).unwrap();
        let names = host.secret_names().unwrap();
        for name in [
            "chatgpt",
            "huggingface",
            "github:account",
            "search:tavily",
            "provider:mine",
        ] {
            assert!(
                names.iter().any(|found| found == name),
                "{name} is missing from {names:?}"
            );
        }
    }
}

#[cfg(test)]
mod pnpm_tests {
    use super::pnpm_locks;

    #[test]
    fn pnpms_folder_is_named_when_pnpm_is_found_or_has_run_here() {
        let local = tempfile::tempdir().unwrap();
        let locks = local.path().join("pnpm-store-operation-locks");
        let of = |found| pnpm_locks(Some(local.path().to_owned()), found);
        assert_eq!(of(false), None, "no pnpm, no folder: nothing is made in the profile");
        assert_eq!(of(true), Some(locks.clone()));
        std::fs::create_dir_all(&locks).unwrap();
        assert_eq!(of(false), Some(locks));
        assert_eq!(pnpm_locks(None, true), None);
    }
}
