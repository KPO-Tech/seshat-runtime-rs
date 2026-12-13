//! What this host can actually enforce, and how a run is launched under it.
//!
//! The handshake reports `level` from here, never from what the client asked
//! for. A capability that can be *created* is not a capability that is
//! *applied*, so the Windows backend only claims the filesystem once every
//! spawn goes through the identity that was created — and says what it still
//! cannot do, per [`docs/spike-windows-toolchain.md`](../docs/spike-windows-toolchain.md). On Linux it is Landlock and
//! seccomp (ADR 0015, `linux.rs`), probed at the handshake.
//!
//! On Windows the identity is created once per session, its package SID is
//! granted each working directory the session runs in, and both are taken back
//! when the session ends. On macOS this reports honestly that
//! nothing is confined yet rather than pretending.

use std::collections::BTreeMap;
use std::io;

#[cfg(windows)]
use std::sync::Mutex;

#[cfg(windows)]
use crate::frame::CAP_JOB_OBJECT;
use crate::frame::{Hello, CAP_LIMITS, LEVEL_NONE};
#[cfg(any(windows, target_os = "linux"))]
use crate::frame::{
    CAP_FS_CONFINE, CAP_NETWORK_DENY, CAP_READ_DENY, LEVEL_DEGRADED, PROFILE_PROJECT,
    PROFILE_STRICT,
};
#[cfg(target_os = "linux")]
use crate::frame::{CAP_LANDLOCK, CAP_SECCOMP, LEVEL_FULL};
use crate::process::Process;

/// The three states a session can be in, spelled out rather than inferred from
/// two `Option`s: a session either has an identity, or it does not and nothing
/// will run.
#[cfg(windows)]
enum Identity {
    Confined(crate::appcontainer::AppContainer),
    /// The `project` profile: see ADR-0002.
    Project(crate::project::ProjectIdentity),
    /// No identity could be created, and the reason. The runtime refuses to
    /// execute against `none`; this side never falls back to the host path.
    Refused(String),
    /// No identity, by construction. Tests only.
    #[cfg(test)]
    Direct,
}

/// How a Linux session confines a command (ADR 0015).
#[cfg(target_os = "linux")]
enum Backend {
    /// Landlock and seccomp apply: each run goes through the helper with its policy.
    Confined {
        project: bool,
        /// The folders a `project` run must not read, as the client named them (resolved at each run).
        deny_read: Vec<String>,
        support: crate::linux::Support,
        /// Whether a command can have mounts of its own here: what covers the refused paths of one let out (23.8e).
        mounts: bool,
    },
    /// Nothing can run, and why. The runtime refuses to execute against `none`.
    Refused(String),
    /// No confinement, by construction. Tests only.
    #[cfg(test)]
    Direct,
}

pub struct Confinement {
    #[cfg(target_os = "linux")]
    backend: Backend,
    #[cfg(windows)]
    identity: Identity,
    /// Working directories already granted to an AppContainer, so a session pays for the traversal once per
    /// directory instead of once per command, and takes them back when it ends.
    #[cfg(windows)]
    granted: Mutex<std::collections::BTreeSet<String>>,
    /// The folders the client keeps unreadable under `project`: none of them is ever opened for writing.
    #[cfg(windows)]
    denied: Vec<String>,
    /// The identifier their refusals name.
    #[cfg(windows)]
    capability_sid: String,
}

impl Confinement {
    /// Nothing can run: the handshake failed before a profile was asked for.
    pub fn none() -> Self {
        #[cfg(windows)]
        let none = Self {
            identity: Identity::Refused("no handshake".to_string()),
            granted: Mutex::new(std::collections::BTreeSet::new()),
            denied: Vec::new(),
            capability_sid: String::new(),
        };
        #[cfg(target_os = "linux")]
        let none = Self {
            backend: Backend::Refused("no handshake".to_string()),
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let none = Self {};

        none
    }

    /// Creates the identity the client's handshake asks for.
    ///
    /// A failure becomes `level: none`, which the runtime treats as a refusal to
    /// execute. Falling back to an unconfined run is the one thing this must
    /// never do. It happens before the answer to the handshake, so `level`
    /// describes something that exists rather than something that might.
    pub fn detect(hello: &Hello) -> Self {
        #[cfg(windows)]
        let identity = match hello.profile.as_str() {
            "" | PROFILE_STRICT => {
                let name = format!("seshat.sandboxd.{}", std::process::id());
                match crate::appcontainer::AppContainer::create_replacing(&name) {
                    Ok(profile) => Identity::Confined(profile),
                    Err(err) => Identity::Refused(err.to_string()),
                }
            }
            PROFILE_PROJECT => match project_identity(hello) {
                Ok(identity) => Identity::Project(identity),
                Err(err) => Identity::Refused(err.to_string()),
            },
            other => Identity::Refused(format!("unknown profile: {other}")),
        };
        #[cfg(target_os = "linux")]
        let detected = Self {
            backend: linux_backend(hello),
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = hello;
        #[cfg(not(any(windows, target_os = "linux")))]
        let detected = Self {};

        #[cfg(windows)]
        let detected = Self {
            identity,
            granted: Mutex::new(std::collections::BTreeSet::new()),
            denied: hello.deny_read.clone(),
            capability_sid: hello.capability_sid.clone(),
        };

        detected
    }

    /// An identity-free launch, for the run loop's own tests.
    ///
    /// Production never gets here: `detect()` is the only constructor the
    /// sidecar uses, and on Windows a session without a profile reports `none`
    /// instead of running. The confined path has its own tests, which measure
    /// the identity rather than the deadline and the output cap.
    #[cfg(test)]
    pub fn direct() -> Self {
        #[cfg(windows)]
        let direct = Self {
            identity: Identity::Direct,
            granted: Mutex::new(std::collections::BTreeSet::new()),
            denied: Vec::new(),
            capability_sid: String::new(),
        };
        #[cfg(target_os = "linux")]
        let direct = Self {
            backend: Backend::Direct,
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let direct = Self {};

        direct
    }

    pub fn level(&self) -> &'static str {
        #[cfg(windows)]
        let level = match &self.identity {
            Identity::Confined(_) | Identity::Project(_) => LEVEL_DEGRADED,
            Identity::Refused(_) => LEVEL_NONE,
            #[cfg(test)]
            Identity::Direct => LEVEL_DEGRADED,
        };
        // Full only when nothing is left open: reads confined too (`strict`) and Unix sockets controlled (ABI 9).
        #[cfg(target_os = "linux")]
        let level = match &self.backend {
            Backend::Confined {
                project, support, ..
            } if !*project && support.unix_sockets => LEVEL_FULL,
            Backend::Confined { .. } => LEVEL_DEGRADED,
            Backend::Refused(_) => LEVEL_NONE,
            #[cfg(test)]
            Backend::Direct => LEVEL_DEGRADED,
        };
        // No backend on macOS: `none` makes the client refuse rather than run unconfined.
        #[cfg(not(any(windows, target_os = "linux")))]
        let level = LEVEL_NONE;

        level
    }

    pub fn capabilities(&self) -> Vec<&'static str> {
        #[cfg(windows)]
        let capabilities = match &self.identity {
            Identity::Confined(_) => {
                vec![CAP_LIMITS, CAP_FS_CONFINE, CAP_NETWORK_DENY, CAP_JOB_OBJECT]
            }
            Identity::Project(_) => vec![CAP_LIMITS, CAP_FS_CONFINE, CAP_READ_DENY, CAP_JOB_OBJECT],
            Identity::Refused(_) => Vec::new(),
            #[cfg(test)]
            Identity::Direct => vec![CAP_LIMITS],
        };
        #[cfg(target_os = "linux")]
        let capabilities = match &self.backend {
            Backend::Confined { project, .. } => {
                let mut capabilities = vec![
                    CAP_LIMITS,
                    CAP_FS_CONFINE,
                    CAP_LANDLOCK,
                    CAP_SECCOMP,
                    CAP_NETWORK_DENY,
                ];
                if *project {
                    capabilities.push(CAP_READ_DENY);
                }
                capabilities
            }
            Backend::Refused(_) => Vec::new(),
            #[cfg(test)]
            Backend::Direct => vec![CAP_LIMITS],
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let capabilities = vec![CAP_LIMITS];

        capabilities
    }

    /// Every missing capability, named. Windows reports `degraded` even with an
    /// identity, because three limits are measured rather than assumed.
    pub fn reasons(&self) -> Vec<String> {
        #[cfg(windows)]
        let reasons = match &self.identity {
            Identity::Confined(_) => vec![
                "git cannot initialise inside the identity: it stats the leading directories of \
                 the working directory, which a package is not allowed to read"
                    .to_string(),
                "a toolchain installed under the user profile is not readable by the identity; one \
                 installed machine-wide is"
                    .to_string(),
                "%TEMP% is not writable inside the identity: temporary files must go to the \
                 working directory"
                    .to_string(),
            ],
            Identity::Project(identity) => {
                let mut reasons = vec![
                    "reads are not confined: only the folders the client named are refused"
                        .to_string(),
                    "the network is open".to_string(),
                    "secrets of this user remain reachable through DPAPI and the Credential Manager"
                        .to_string(),
                ];
                if identity.elevated() {
                    reasons.push(
                        "Git Bash cannot start while the app runs as an administrator".to_string(),
                    );
                }
                reasons
            }
            Identity::Refused(refusal) => {
                vec![format!("no identity: {refusal}")]
            }
            #[cfg(test)]
            Identity::Direct => Vec::new(),
        };
        #[cfg(target_os = "linux")]
        let reasons = match &self.backend {
            Backend::Confined {
                project, support, ..
            } => {
                let mut reasons = Vec::new();
                if *project {
                    reasons.push(
                        "reads are not confined: only the folders the client named are refused"
                            .to_string(),
                    );
                }
                if !support.unix_sockets {
                    reasons.push(
                        "a command can connect to a local socket it can name, such as a container daemon's: the \
                         kernel controls that from Linux 6.15"
                            .to_string(),
                    );
                }
                reasons
            }
            Backend::Refused(refusal) => vec![format!("no sandbox: {refusal}")],
            #[cfg(test)]
            Backend::Direct => Vec::new(),
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let reasons = vec![
            "filesystem confinement is not implemented on this platform".to_string(),
            "network confinement is not implemented on this platform".to_string(),
        ];

        reasons
    }

    /// Starts `command` under this host's confinement; with `input`, its stdin is a
    /// pipe the client feeds (protocol 1.2) instead of the null device.
    ///
    /// On Windows the working directory is granted to the session's package SID
    /// first; a launch without that grant would start and then fail on its first
    /// write, which is a worse error than a refusal here. `writable` names the other
    /// folders the command may write (1.3).
    // One argument more than Clippy likes: the run's own fields, which each platform reads differently.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    pub fn spawn(
        &self,
        program: &str,
        args: &[String],
        command: &str,
        env: &BTreeMap<String, String>,
        work_dir: &str,
        writable: &[String],
        input: bool,
        allow_network: bool,
    ) -> io::Result<Process> {
        #[cfg(windows)]
        let spawned = match &self.identity {
            Identity::Confined(profile) => {
                // A grant of this profile lasts as long as the session, which runs other commands.
                if !writable.is_empty() {
                    return Err(io::Error::other(
                        "the strict profile takes no other writable folder",
                    ));
                }
                if !work_dir.is_empty() {
                    self.grant(profile, work_dir)?;
                }
                let line = command_line(program, args, command);
                profile.launch(&line, env, work_dir, input)
            }
            Identity::Project(identity) => {
                // Before the folder is marked: what is inside a refused folder is not.
                check_working_directory(work_dir, &resolved(&self.denied))?;
                if !work_dir.is_empty() {
                    identity.grant(std::path::Path::new(work_dir))?;
                }
                check_writable(writable, &self.denied)?;
                for folder in writable {
                    identity.grant(std::path::Path::new(folder))?;
                }
                let path = env
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
                    .map_or("", |(_, value)| value.as_str());
                let (shell, bin) = identity.shell(program, path)?;
                let env = match bin {
                    Some(bin) => with_path_first(env, &bin),
                    None => env.clone(),
                };
                let line = command_line(&shell, args, command);
                identity.launch(&line, &env, work_dir, input)
            }
            Identity::Refused(refusal) => Err(io::Error::other(format!("no identity: {refusal}"))),
            #[cfg(test)]
            Identity::Direct => {
                let mut argv = args.to_vec();
                argv.push(command.to_string());
                crate::process::spawn(program, &argv, env, work_dir, input)
            }
        };
        #[cfg(target_os = "linux")]
        let spawned = {
            let mut argv = args.to_vec();
            argv.push(command.to_string());
            match &self.backend {
                Backend::Confined {
                    project, deny_read, ..
                } => {
                    check_writable(writable, deny_read)?;
                    let mut policy = if *project {
                        let denied = crate::linux::denied_paths(deny_read);
                        check_working_directory(work_dir, &denied)?;
                        crate::linux::project_policy(work_dir, &denied, allow_network)
                    } else {
                        crate::linux::strict_policy(work_dir)
                    };
                    policy.allow_writes(writable);
                    // The tools' caches: a folder of the sandbox's own, unless it is, or holds, a kept one.
                    let caches = project
                        .then(crate::linux::cache_folder)
                        .flatten()
                        .map(|folder| folder.display().to_string())
                        .filter(|folder| {
                            check_writable(std::slice::from_ref(folder), deny_read).is_ok()
                        });
                    let env = match &caches {
                        Some(folder) => {
                            policy.allow_writes(std::slice::from_ref(folder));
                            crate::linux::with_caches(env, std::path::Path::new(folder))
                        }
                        None => env.clone(),
                    };
                    let helper = crate::linux::helper_arguments(&policy, program, &argv)?;
                    let itself = std::env::current_exe()?;
                    crate::process::spawn(&itself.to_string_lossy(), &helper, &env, work_dir, input)
                }
                Backend::Refused(refusal) => {
                    Err(io::Error::other(format!("no sandbox: {refusal}")))
                }
                #[cfg(test)]
                Backend::Direct => crate::process::spawn(program, &argv, env, work_dir, input),
            }
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let spawned = {
            let mut argv = args.to_vec();
            argv.push(command.to_string());
            crate::process::spawn(program, &argv, env, work_dir, input)
        };

        spawned
    }

    /// Starts `command` let out of the confinement of writes (1.4): it writes wherever the person can, and what the
    /// session keeps unreadable stays refused to it. `project` only: `strict` promises its confinement for every run.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    pub fn spawn_unconfined(
        &self,
        program: &str,
        args: &[String],
        command: &str,
        env: &BTreeMap<String, String>,
        work_dir: &str,
        input: bool,
        allow_network: bool,
    ) -> io::Result<Process> {
        let only_project = || io::Error::other("only the project profile lets a command out");
        #[cfg(windows)]
        let spawned = match &self.identity {
            Identity::Project(identity) => {
                check_working_directory(work_dir, &resolved(&self.denied))?;
                let line = command_line(program, args, command);
                identity.launch_unconfined(&line, env, work_dir, input)
            }
            Identity::Confined(_) => Err(only_project()),
            Identity::Refused(refusal) => Err(io::Error::other(format!("no identity: {refusal}"))),
            #[cfg(test)]
            Identity::Direct => Err(only_project()),
        };
        #[cfg(target_os = "linux")]
        let spawned = match &self.backend {
            Backend::Confined {
                project: true,
                deny_read,
                mounts,
                ..
            } => {
                let mut argv = args.to_vec();
                argv.push(command.to_string());
                let denied = crate::linux::denied_paths(deny_read);
                // A working directory inside a refused folder: the command does not run, as a confined one.
                check_working_directory(work_dir, &denied)?;
                let policy = crate::linux::unconfined_policy(&denied, allow_network, *mounts);
                let helper = crate::linux::helper_arguments(&policy, program, &argv)?;
                let itself = std::env::current_exe()?;
                crate::process::spawn(&itself.to_string_lossy(), &helper, env, work_dir, input)
            }
            Backend::Refused(refusal) => Err(io::Error::other(format!("no sandbox: {refusal}"))),
            _ => Err(only_project()),
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let spawned: io::Result<Process> = Err(only_project());

        spawned
    }

    /// Guards the files that run later of the folders a command is about to write (23.6), and returns what the sidecar
    /// has to watch for itself: what the system cannot hold, put back when the command ends. A folder that may not be
    /// written is left to `spawn`, which refuses the command.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(unused_variables))]
    pub fn guard(&self, work_dir: &str, writable: &[String]) -> crate::guard::Watch {
        let folders: Vec<&std::path::Path> = std::iter::once(work_dir)
            .chain(writable.iter().map(String::as_str))
            .filter(|folder| !folder.is_empty())
            .map(std::path::Path::new)
            .collect();
        // Nothing is kept or read where the command could write it.
        #[cfg(target_os = "linux")]
        let temporary = crate::linux::TEMPORARY.iter().map(std::path::Path::new);
        #[cfg(not(target_os = "linux"))]
        let temporary = std::iter::empty::<&std::path::Path>();
        let open: Vec<&std::path::Path> = folders.iter().copied().chain(temporary).collect();
        let private = crate::accept::private()
            .filter(|private| !open.iter().any(|folder| private.starts_with(folder)));
        #[allow(unused_mut)]
        let mut watch = crate::guard::Watch::keeping(private.clone());
        #[cfg(windows)]
        if matches!(self.identity, Identity::Project(_))
            && check_writable(writable, &self.denied).is_ok()
        {
            for folder in folders {
                // Where the rights cannot be written, what is there is watched instead.
                let held = crate::project::guard(&self.capability_sid, folder).is_ok();
                watch.folder(folder, !held);
            }
        }
        #[cfg(target_os = "linux")]
        if matches!(self.backend, Backend::Confined { .. }) {
            let state = private.map(|private| private.join("guard"));
            for folder in folders {
                watch.beside(folder, state.as_deref());
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = (folders, private);
        watch
    }

    /// What a command let out that failed is told, where what keeps it from the refused paths also holds it back: on
    /// Linux, without mounts of its own, it makes nothing directly in a folder that holds one (23.8e).
    pub fn let_out_limit(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        if let Backend::Confined {
            project: true,
            deny_read,
            mounts: false,
            ..
        } = &self.backend
        {
            if !crate::linux::denied_paths(deny_read).is_empty() {
                return Some(
                    "this system lets a command have no mounts of its own, so one let out makes nothing directly in a \
                     folder that holds a folder kept out of reach, such as the home folder, nor reads there what was \
                     made since it started"
                        .to_owned(),
                );
            }
        }
        None
    }

    /// After a command let out ended: writes again any refusal it took off a folder, and says each one. Windows keeps a
    /// refusal in the folder's rights, which a command that writes anywhere may change; Linux's is the kernel's.
    pub fn restore_refusals(&self) -> Vec<String> {
        #[cfg(windows)]
        let said = self
            .denied
            .iter()
            .filter(|folder| !folder.is_empty())
            .filter_map(|folder| {
                let path = std::path::Path::new(folder);
                match crate::project::restore(&self.capability_sid, path) {
                    Ok(false) => None,
                    Ok(true) => Some(format!(
                        "the command took the refusal off {folder}: it is written again"
                    )),
                    Err(error) => Some(format!(
                        "the refusal of {folder} could not be written again: {error}"
                    )),
                }
            })
            .collect();
        #[cfg(not(windows))]
        let said = Vec::new();

        said
    }

    #[cfg(windows)]
    fn grant(&self, profile: &crate::appcontainer::AppContainer, work_dir: &str) -> io::Result<()> {
        let mut granted = self
            .granted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if granted.contains(work_dir) {
            return Ok(());
        }
        profile.grant(std::path::Path::new(work_dir))?;
        granted.insert(work_dir.to_string());
        Ok(())
    }
}

impl Drop for Confinement {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let granted = self
                .granted
                .lock()
                .map(|granted| granted.clone())
                .unwrap_or_default();
            for dir in granted {
                // Best effort: a destructor cannot report anything. The grant is inert
                // once the profile that named it is gone. The project profile's label
                // stays: another session may be working in this folder, and taking it
                // back would stop that session's writes.
                let dir = std::path::Path::new(&dir);
                if let Identity::Confined(profile) = &self.identity {
                    let _ = profile.revoke(dir);
                }
            }
        }
    }
}

/// Refuses a folder to be opened for writing that is not an absolute folder, or that is, holds or is inside a folder
/// the client keeps unreadable: what may not be read may not be replaced either.
#[cfg(any(windows, target_os = "linux"))]
fn check_writable(writable: &[String], denied: &[String]) -> io::Result<()> {
    let denied = resolved(denied);
    for folder in writable {
        let path = std::path::Path::new(folder);
        let real = std::fs::canonicalize(path)
            .ok()
            .filter(|real| path.is_absolute() && real.is_dir())
            .ok_or_else(|| {
                io::Error::other(format!(
                    "{folder} cannot be opened for writing: it is not a folder named from its root"
                ))
            })?;
        if denied
            .iter()
            .any(|kept| real.starts_with(kept) || kept.starts_with(&real))
        {
            return Err(io::Error::other(format!(
                "{folder} cannot be opened for writing: it is, holds or is inside a folder kept unreadable"
            )));
        }
    }
    Ok(())
}

/// What the paths the client names are on this machine, those that are there.
#[cfg(any(windows, target_os = "linux"))]
fn resolved(paths: &[String]) -> Vec<std::path::PathBuf> {
    paths
        .iter()
        .filter(|path| !path.is_empty())
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect()
}

/// Refuses a working directory that is, or is inside, a folder the client keeps unreadable: the command would work in
/// what it may not read.
#[cfg(any(windows, target_os = "linux"))]
fn check_working_directory(work_dir: &str, denied: &[std::path::PathBuf]) -> io::Result<()> {
    let Ok(real) = std::fs::canonicalize(work_dir) else {
        return Ok(());
    };
    if denied.iter().any(|kept| real.starts_with(kept)) {
        return Err(io::Error::other(format!(
            "{work_dir} is inside a folder kept unreadable: no command runs there"
        )));
    }
    Ok(())
}

/// What this kernel lets the sidecar do for the profile the client asked for (ADR 0015). A session that cannot keep
/// its promise does not start: it is `none`, and the runtime refuses to execute against it.
#[cfg(target_os = "linux")]
fn linux_backend(hello: &Hello) -> Backend {
    let project = match hello.profile.as_str() {
        "" | PROFILE_STRICT => false,
        PROFILE_PROJECT => true,
        other => return Backend::Refused(format!("unknown profile: {other}")),
    };
    let support = crate::linux::Support::probe();
    if !support.landlock {
        return Backend::Refused(
            "this kernel does not enforce Landlock (Linux 5.13 or later, with Landlock enabled in the boot options)"
                .to_string(),
        );
    }
    if !support.seccomp {
        return Backend::Refused(
            "seccomp filters cannot be built for this architecture".to_string(),
        );
    }
    Backend::Confined {
        project,
        deny_read: hello.deny_read.clone(),
        support,
        // Asked where a command may be let out.
        mounts: project && crate::hide::possible(),
    }
}

/// `env` with `dir` first on the search path, whichever spelling the client used.
#[cfg(windows)]
fn with_path_first(env: &BTreeMap<String, String>, dir: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut path = String::new();
    for (key, value) in env {
        if key.eq_ignore_ascii_case("PATH") {
            path = value.clone();
        } else {
            out.insert(key.clone(), value.clone());
        }
    }
    out.insert("PATH".to_string(), format!("{dir};{path}"));
    out
}

/// The `project` identity, with what it must not read protected first: a session that
/// cannot keep its promise on one folder does not start.
#[cfg(windows)]
fn project_identity(hello: &Hello) -> io::Result<crate::project::ProjectIdentity> {
    if hello.capability_sid.is_empty() {
        return Err(io::Error::other(
            "the project profile needs a capability SID",
        ));
    }
    for path in &hello.deny_read {
        crate::project::protect(&hello.capability_sid, std::path::Path::new(path))
            .map_err(|err| io::Error::other(format!("could not protect {path}: {err}")))?;
    }
    crate::project::ProjectIdentity::create(&hello.capability_sid)
}

/// Builds the `lpCommandLine` `CreateProcessW` takes: the interpreter, its
/// arguments, and the client's command last.
///
/// `cmd /C` takes the rest of the line as written, so for it the command is appended
/// as it is: quoting it would make the shell strip those quotes back off. Every other
/// interpreter gets its arguments from the C runtime's parsing of the line, and
/// `bash -c` takes one argument as the script, so there the command must be one
/// argument: unquoted, bash would run only its first word.
#[cfg(windows)]
fn command_line(program: &str, args: &[String], command: &str) -> String {
    let mut line = String::with_capacity(program.len() + command.len() + args.len() * 8 + 2);
    push_argument(&mut line, program);
    for arg in args {
        line.push(' ');
        push_argument(&mut line, arg);
    }
    line.push(' ');
    if is_cmd(program) {
        line.push_str(command);
    } else {
        push_quoted(&mut line, command);
    }
    line
}

#[cfg(windows)]
fn is_cmd(program: &str) -> bool {
    let name = program
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(program);
    name.eq_ignore_ascii_case("cmd.exe") || name.eq_ignore_ascii_case("cmd")
}

/// One argument, by the rules `CommandLineToArgvW` and the C runtime read back: a
/// quote is escaped with a backslash, and backslashes double only before a quote.
#[cfg(windows)]
fn push_quoted(line: &mut String, argument: &str) {
    line.push('"');
    let mut backslashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                line.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                line.push('"');
                backslashes = 0;
            }
            _ => {
                line.extend(std::iter::repeat_n('\\', backslashes));
                line.push(c);
                backslashes = 0;
            }
        }
    }
    line.extend(std::iter::repeat_n('\\', backslashes * 2));
    line.push('"');
}

#[cfg(windows)]
fn push_argument(line: &mut String, argument: &str) {
    let needs_quotes = argument.contains(' ') || argument.contains('\t');
    if needs_quotes && !(argument.starts_with('"') && argument.ends_with('"')) {
        line.push('"');
        line.push_str(argument);
        line.push('"');
    } else {
        line.push_str(argument);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn cmd_takes_the_command_as_written() {
        let args = vec!["/C".to_string()];
        let line = command_line("C:\\Windows\\System32\\cmd.exe", &args, "echo \"a b\" > f");
        assert_eq!(line, "C:\\Windows\\System32\\cmd.exe /C echo \"a b\" > f");
    }

    /// Unquoted, `bash -c` ran only the first word: `git status` printed git's help and
    /// `echo x > f` wrote nothing and exited 0. Found by running the real chain.
    #[cfg(windows)]
    #[test]
    fn any_other_interpreter_takes_the_command_as_one_argument() {
        let args = vec!["-c".to_string()];
        let line = command_line(
            "C:\\Program Files\\Git\\usr\\bin\\bash.exe",
            &args,
            "echo \"a b\" > f",
        );
        assert_eq!(
            line,
            "\"C:\\Program Files\\Git\\usr\\bin\\bash.exe\" -c \"echo \\\"a b\\\" > f\""
        );
    }

    #[cfg(windows)]
    #[test]
    fn backslashes_double_only_before_a_quote() {
        let quoted = |text: &str| {
            let mut line = String::new();
            push_quoted(&mut line, text);
            line
        };
        assert_eq!(quoted("C:\\dir\\f"), "\"C:\\dir\\f\"");
        assert_eq!(quoted("C:\\dir\\"), "\"C:\\dir\\\\\"");
        assert_eq!(quoted("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    /// A host with no identity reports that, rather than claiming a confinement
    /// it cannot apply.
    #[cfg(windows)]
    #[test]
    fn an_identity_that_could_not_be_created_is_reported_as_none() {
        let confinement = Confinement {
            identity: Identity::Refused("denied".to_string()),
            granted: Mutex::new(std::collections::BTreeSet::new()),
            denied: Vec::new(),
            capability_sid: String::new(),
        };
        assert_eq!(confinement.level(), LEVEL_NONE);
        assert!(confinement.capabilities().is_empty());
        assert!(confinement.reasons()[0].contains("denied"));
    }

    #[cfg(windows)]
    #[test]
    fn a_session_with_an_identity_claims_both_confinements_and_names_its_limits() {
        let confinement = Confinement::detect(&Hello::default());
        assert_eq!(
            confinement.level(),
            LEVEL_DEGRADED,
            "reasons: {:?}",
            confinement.reasons()
        );
        let capabilities = confinement.capabilities();
        assert!(capabilities.contains(&CAP_FS_CONFINE), "{capabilities:?}");
        assert!(capabilities.contains(&CAP_NETWORK_DENY), "{capabilities:?}");
        assert!(capabilities.contains(&CAP_JOB_OBJECT), "{capabilities:?}");
        assert_eq!(confinement.reasons().len(), 3);
    }

    #[cfg(windows)]
    #[test]
    fn the_project_profile_names_what_it_leaves_open_and_claims_no_network_confinement() {
        let confinement = Confinement::detect(&Hello {
            profile: PROFILE_PROJECT.to_string(),
            capability_sid: "S-1-5-21-1111111111-2222222222-3333333333-4444444444".to_string(),
            ..Hello::default()
        });
        assert_eq!(
            confinement.level(),
            LEVEL_DEGRADED,
            "reasons: {:?}",
            confinement.reasons()
        );
        let capabilities = confinement.capabilities();
        assert!(capabilities.contains(&CAP_FS_CONFINE), "{capabilities:?}");
        assert!(
            !capabilities.contains(&CAP_NETWORK_DENY),
            "{capabilities:?}"
        );
        let reasons = confinement.reasons().join(" ");
        assert!(reasons.contains("network"), "{reasons}");
        assert!(reasons.contains("reads"), "{reasons}");
    }

    /// A dev server has a sidecar of its own, on the folder the main sidecar works in, so
    /// one session ending must not take the folder from the other.
    #[cfg(windows)]
    #[test]
    fn a_session_ending_leaves_the_folder_to_the_one_still_using_it() {
        let home = std::env::var_os("USERPROFILE").expect("USERPROFILE");
        let dir = std::path::Path::new(&home).join(format!(
            "seshat-sandboxd-test-shared-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create the folder");
        let work = dir.display().to_string();

        let mut env = BTreeMap::new();
        for key in ["PATH", "SystemRoot", "SystemDrive", "ComSpec"] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.to_string(), value);
            }
        }
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let args = ["/d".to_string(), "/c".to_string()];
        let write = |confinement: &Confinement, file: &str| {
            confinement
                .spawn(
                    &comspec,
                    &args,
                    &format!("echo x>{file}"),
                    &env,
                    &work,
                    &[],
                    false,
                    false,
                )
                .expect("spawn")
                .wait()
                .expect("wait")
        };

        let hello = Hello {
            profile: PROFILE_PROJECT.to_string(),
            capability_sid: "S-1-5-21-1111111111-2222222222-3333333333-4444444444".to_string(),
            ..Hello::default()
        };
        let main = Confinement::detect(&hello);
        let server = Confinement::detect(&hello);
        assert_eq!(write(&main, "main.txt"), 0);
        assert_eq!(write(&server, "server.txt"), 0);
        drop(server);
        let after = write(&main, "after.txt");
        drop(main);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after, 0, "the session still running lost the folder");
    }

    #[cfg(windows)]
    #[test]
    fn a_command_writes_the_other_folders_it_is_given_but_no_kept_one() {
        let home = std::env::var_os("USERPROFILE").expect("USERPROFILE");
        let root = std::path::Path::new(&home).join(format!(
            "seshat-sandboxd-test-writable-{}",
            std::process::id()
        ));
        let [work, other, secret] = ["work", "other", "other\\secret"].map(|name| root.join(name));
        for folder in [&work, &secret] {
            std::fs::create_dir_all(folder).expect("create the folders");
        }
        let text = |path: &std::path::Path| path.display().to_string();
        let mut env = BTreeMap::new();
        for key in ["PATH", "SystemRoot", "SystemDrive", "ComSpec"] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.to_string(), value);
            }
        }
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let args = ["/d".to_string(), "/c".to_string()];
        let write = |confinement: &Confinement, file: &std::path::Path, writable: &[String]| {
            confinement
                .spawn(
                    &comspec,
                    &args,
                    &format!("echo x>{}", file.display()),
                    &env,
                    &text(&work),
                    writable,
                    false,
                    false,
                )
                .map(|mut child| child.wait().expect("wait"))
        };
        let sid = "S-1-5-21-1111111111-2222222222-3333333333-4444444445";
        let session = Confinement::detect(&Hello {
            profile: PROFILE_PROJECT.to_string(),
            capability_sid: sid.to_string(),
            deny_read: vec![text(&secret)],
            ..Hello::default()
        });
        let free = root.join("free");
        std::fs::create_dir_all(&free).expect("create the folder");
        let file = free.join("x.txt");
        assert_ne!(write(&session, &file, &[]).expect("spawn"), 0);
        assert_eq!(write(&session, &file, &[text(&free)]).expect("spawn"), 0);
        // Taken back, the same session no longer writes there.
        crate::project::release(&free, &[]).expect("release");
        assert_ne!(write(&session, &file, &[]).expect("spawn"), 0);
        // A folder that holds a kept one, the kept one, a relative path and a folder that is not there.
        for refused in [
            text(&other),
            text(&secret),
            "other".to_string(),
            text(&root.join("none")),
        ] {
            let error = write(&session, &file, std::slice::from_ref(&refused))
                .expect_err(&refused)
                .to_string();
            assert!(error.contains("cannot be opened for writing"), "{error}");
        }
        assert!(!crate::project::is_marked(&other));
        let strict = Confinement::detect(&Hello::default());
        let error = write(&strict, &file, &[text(&free)])
            .expect_err("strict")
            .to_string();
        assert!(error.contains("strict profile"), "{error}");

        crate::project::unprotect(sid, &secret).expect("unprotect");
        drop((session, strict));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn a_command_let_out_writes_anywhere_is_refused_the_kept_folders_and_leaves_them_refused() {
        let home = std::env::var_os("USERPROFILE").expect("USERPROFILE");
        let root = std::path::Path::new(&home).join(format!(
            "seshat-sandboxd-test-outside-{}",
            std::process::id()
        ));
        let [work, other, secret] = ["work", "other", "secret"].map(|name| root.join(name));
        for folder in [&work, &other, &secret] {
            std::fs::create_dir_all(folder).expect("create the folders");
        }
        std::fs::write(secret.join("key.txt"), "HIDDEN").unwrap();
        let text = |path: &std::path::Path| path.display().to_string();
        let sid = "S-1-5-21-1111111111-2222222222-3333333333-4444444446";
        crate::project::protect(sid, &secret).expect("protect");
        let session = Confinement::detect(&Hello {
            profile: PROFILE_PROJECT.to_string(),
            capability_sid: sid.to_string(),
            deny_read: vec![text(&secret)],
            ..Hello::default()
        });
        let env: BTreeMap<String, String> =
            ["PATH", "SystemRoot", "SystemDrive", "ComSpec", "TEMP"]
                .iter()
                .filter_map(|key| Some((key.to_string(), std::env::var(key).ok()?)))
                .collect();
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let args = ["/d".to_string(), "/c".to_string()];
        let out = |line: &str| {
            let mut child = session
                .spawn_unconfined(&comspec, &args, line, &env, &text(&work), false, false)
                .expect("spawn");
            let mut said = String::new();
            if let Some(mut stdout) = child.take_stdout() {
                std::io::Read::read_to_string(&mut stdout, &mut said).ok();
            }
            (child.wait().expect("wait"), said)
        };

        let file = other.join("x.txt");
        assert_eq!(out(&format!("echo x>{}", file.display())).0, 0);
        assert!(file.is_file(), "it writes outside its folder");
        let (_, said) = out("echo %TEMP%");
        assert_eq!(said.trim(), env["TEMP"], "the environment as sent");
        let key = secret.join("key.txt");
        let read = format!("type {}", key.display());
        let (code, said) = out(&read);
        assert!(code != 0 && !said.contains("HIDDEN"), "{said}");
        // A child of it is refused too.
        let (_, said) = out(&format!("cmd /d /c {read}"));
        assert!(!said.contains("HIDDEN"), "{said}");
        // Nor is it changed, added to or moved (23.8l).
        out(&format!("echo changed>{}", key.display()));
        out(&format!("echo new>{}", secret.join("new.txt").display()));
        out(&format!("ren {} taken", secret.display()));
        assert_eq!(std::fs::read_to_string(&key).unwrap(), "HIDDEN");
        assert_eq!(std::fs::read_dir(&secret).unwrap().count(), 1);
        // No command runs in a folder inside a kept one, confined or let out.
        let below = secret.join("below");
        std::fs::create_dir(&below).unwrap();
        for let_out in [false, true] {
            let spawned = if let_out {
                session.spawn_unconfined(&comspec, &args, "echo", &env, &text(&below), false, false)
            } else {
                session.spawn(
                    &comspec,
                    &args,
                    "echo",
                    &env,
                    &text(&below),
                    &[],
                    false,
                    false,
                )
            };
            let error = spawned.map(|_| ()).expect_err("inside").to_string();
            assert!(error.contains("kept unreadable"), "{error}");
        }
        assert!(!crate::project::is_marked(&below));
        std::fs::remove_dir(&below).unwrap();
        assert!(
            session.restore_refusals().is_empty(),
            "nothing was taken off"
        );
        // A command that resets the rights of a folder above takes the refusal off; it is written again, and said.
        out(&format!("icacls {} /reset /t /q", root.display()));
        assert!(
            out(&read).1.contains("HIDDEN"),
            "the refusal holds against what a command reads, not against one that changes the rights"
        );
        let said = session.restore_refusals();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("written again"), "{said:?}");
        assert!(!out(&read).1.contains("HIDDEN"));

        let strict = Confinement::detect(&Hello::default());
        let error = strict
            .spawn_unconfined(&comspec, &args, "echo", &env, &text(&work), false, false)
            .map(|_| ())
            .expect_err("strict")
            .to_string();
        assert!(error.contains("project profile"), "{error}");

        crate::project::unprotect(sid, &secret).expect("unprotect");
        drop((session, strict));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn a_run_guards_what_runs_later_and_moves_aside_what_it_creates_there() {
        let home = std::env::var_os("USERPROFILE").expect("USERPROFILE");
        let work = std::path::Path::new(&home)
            .join(format!("seshat-sandboxd-test-later-{}", std::process::id()));
        std::fs::create_dir_all(work.join(".git").join("hooks")).expect("create");
        std::fs::write(work.join(".git").join("config"), "mine").expect("config");
        let sid = "S-1-5-21-1111111111-2222222222-3333333333-4444444447";
        let session = std::sync::Arc::new(Confinement::detect(&Hello {
            profile: PROFILE_PROJECT.to_string(),
            capability_sid: sid.to_string(),
            ..Hello::default()
        }));
        let env: BTreeMap<String, String> = ["PATH", "SystemRoot", "SystemDrive", "ComSpec"]
            .iter()
            .filter_map(|key| Some((key.to_string(), std::env::var(key).ok()?)))
            .collect();
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let run = crate::frame::Run {
            run_id: "r1".to_string(),
            command: "echo x>>.git\\config & echo obey>SESHAT.md & echo done>done.txt".to_string(),
            shell: vec![comspec, "/d".to_string(), "/c".to_string()],
            work_dir: work.display().to_string(),
            env,
            allow_network: false,
            timeout_ms: 20_000,
            max_output_bytes: 0,
            input: false,
            writable: Vec::new(),
            unconfined: false,
        };
        let (_keep, cancel) = std::sync::mpsc::channel();
        let outcome = crate::exec::execute(&run, &mut |_, _| Ok(()), &cancel, None, &session);
        assert_eq!(
            std::fs::read_to_string(work.join(".git").join("config")).unwrap(),
            "mine"
        );
        assert!(work.join("done.txt").is_file(), "{outcome:?}");
        assert!(!work.join("SESHAT.md").exists());
        assert!(work.join("SESHAT.md.seshat-refused").is_file());
        assert_eq!(outcome.violations.len(), 1, "{:?}", outcome.violations);

        crate::project::unguard(sid, &work).expect("unguard");
        drop(session);
        let _ = std::fs::remove_dir_all(&work);
    }

    #[cfg(windows)]
    #[test]
    fn a_profile_that_cannot_be_applied_refuses_the_session() {
        for hello in [
            Hello {
                profile: "root".to_string(),
                ..Hello::default()
            },
            Hello {
                profile: PROFILE_PROJECT.to_string(),
                ..Hello::default()
            },
            Hello {
                profile: PROFILE_PROJECT.to_string(),
                capability_sid: "not-a-sid".to_string(),
                ..Hello::default()
            },
        ] {
            let confinement = Confinement::detect(&hello);
            assert_eq!(confinement.level(), LEVEL_NONE, "{:?}", hello.profile);
            assert!(confinement.capabilities().is_empty());
        }
    }
}
