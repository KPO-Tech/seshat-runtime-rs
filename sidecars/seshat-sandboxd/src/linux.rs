//! The Linux backend (ADR 0015): Landlock for the filesystem, seccomp for the network.
//!
//! The sidecar does not confine itself: it serves the protocol and must stay free. For each run the parent computes a
//! [`Policy`] and starts *itself* again as a helper (`seshat-sandboxd __confined <policy> <program> <args>...`). The
//! helper applies the policy to its own process and then `exec`s the shell, so the command inherits it and nothing is
//! confined but the command. No `unsafe` and no `pre_exec` are needed, and a failure in the helper is a failure of the
//! run, never a command that runs unconfined.
//!
//! What the kernel really enforces is probed once at the handshake ([`Support::probe`]); the level and the capabilities
//! come from that probe, never from what the client asked for.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};

use landlock::{
    make_bitflags, path_beneath_rules, Access, AccessFs, CompatLevel, Compatible, Ruleset,
    RulesetAttr, RulesetCreatedAttr, RulesetStatus, ABI,
};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};
use serde::{Deserialize, Serialize};

/// The first argument of the helper: the sidecar started again to confine one command.
pub const HELPER: &str = "__confined";

/// The folders of the system a `strict` command may read, beside its working directory.
const SYSTEM_READS: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/etc", "/opt", "/proc", "/sys",
];

/// The folders every command may write, beside its working directory.
pub(crate) const TEMPORARY: &[&str] = &["/tmp", "/var/tmp", "/dev/shm"];

/// The variables that say where a tool keeps what it downloads and builds, and the folder of the sandbox's cache each
/// is given (23.8d).
const CACHES: [(&str, &str); 5] = [
    ("npm_config_cache", "npm"),
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
    ("GOCACHE", "go-build"),
    ("GOPATH", "go"),
];

/// The folder confined commands keep their tools' caches in: one of the sandbox's own in the person's cache folder,
/// theirs alone, made when it is not there. `None` where this account has no place for it.
pub fn cache_folder() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = set("XDG_CACHE_HOME").or_else(|| Some(set("HOME")?.join(".cache")))?;
    made_for_the_person(&base.join("seshat-sandboxd-cache"))
}

/// `folder`, made if needed and closed to everyone else; `None` when it cannot be, or is not a folder.
fn made_for_the_person(folder: &Path) -> Option<PathBuf> {
    // What commands may not write (`accept::private`) never lies in what they may.
    if crate::accept::private().is_some_and(|kept| kept.starts_with(folder)) {
        return None;
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .ok()?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).ok()?;
    std::fs::canonicalize(folder).ok()
}

/// `env` with the tools' caches under `folder`, in place of what it said of them: a cache a confined command cannot
/// write fails late and far from its cause. `HOME` and `XDG_CACHE_HOME` stay, so that a tool still reads what the
/// person keeps there.
pub fn with_caches(env: &BTreeMap<String, String>, folder: &Path) -> BTreeMap<String, String> {
    let replaced = |key: &str| {
        // npm reads its variables whatever their case; Go's module cache follows `GOPATH` once it is not named apart.
        key.eq_ignore_ascii_case("npm_config_cache")
            || key == "GOMODCACHE"
            || CACHES.iter().any(|(name, _)| key == *name)
    };
    let mut out: BTreeMap<String, String> = env
        .iter()
        .filter(|(key, _)| !replaced(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (name, under) in CACHES {
        out.insert(name.to_owned(), folder.join(under).display().to_string());
    }
    out
}

/// What one command is allowed, as the helper applies it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Folders and files that can be read (and executed).
    pub read: Vec<PathBuf>,
    /// Folders that can be read, written, created in and removed from.
    pub write: Vec<PathBuf>,
    /// Whether `socket()` for the internet (and raw packets) is refused.
    pub deny_network: bool,
    /// The refused paths of a run confined in its writes: one inside a folder of `write`, or holding one, is hidden by
    /// a mount, since no rule takes it back out of that folder ([`crate::hide`]).
    #[serde(default)]
    pub refused: Vec<PathBuf>,
}

/// What this kernel applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Support {
    /// Landlock confines the filesystem (Linux 5.13 and later, enabled).
    pub landlock: bool,
    /// Landlock also controls the connection to a Unix socket by its path (ABI 9, Linux 6.15 and later).
    pub unix_sockets: bool,
    /// The seccomp filter that refuses network sockets can be built for this architecture.
    pub seccomp: bool,
}

impl Support {
    /// Asks the kernel. Nothing is applied to this process: a ruleset is created and dropped.
    pub fn probe() -> Self {
        let handles = |access: landlock::BitFlags<AccessFs>| {
            Ruleset::default()
                .set_compatibility(CompatLevel::HardRequirement)
                .handle_access(access)
                .and_then(Ruleset::create)
                .is_ok()
        };
        let landlock = handles(AccessFs::from_all(ABI::V1));
        Self {
            landlock,
            unix_sockets: landlock && handles(make_bitflags!(AccessFs::{ResolveUnix})),
            seccomp: network_filter().is_ok(),
        }
    }
}

/// The folders readable without `deny`: `root` and everything below it, except what names or contains a denied path
/// (Landlock only adds permissions, so "everything but `~/.ssh`" is the list of every sibling along the way).
///
/// `deny` holds real paths (links resolved). A link is granted by its target, and left out when its target is, or
/// contains, a denied path: granting it would hand over what is denied. Folders that cannot be listed are left out.
pub fn readable_except(root: &Path, deny: &[PathBuf]) -> Vec<PathBuf> {
    if deny.iter().any(|path| path == root) {
        return Vec::new();
    }
    if !deny.iter().any(|path| path.starts_with(root)) {
        return vec![root.to_path_buf()];
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut readable = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            if let Ok(target) = std::fs::canonicalize(&path) {
                if !deny.iter().any(|denied| denied.starts_with(&target)) {
                    readable.push(target);
                }
            }
        } else {
            readable.extend(readable_except(&path, deny));
        }
    }
    readable
}

/// The paths of `names` that exist, as real paths.
fn existing<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<PathBuf> {
    names
        .into_iter()
        .filter_map(|name| std::fs::canonicalize(name).ok())
        .collect()
}

/// The policy of a `project` run: reads everywhere but the denied folders, writes in the working directory and the
/// temporary folders, the network when the run asks for it.
pub fn project_policy(work_dir: &str, deny_read: &[PathBuf], allow_network: bool) -> Policy {
    let mut read = readable_except(Path::new("/"), deny_read);
    // The working directory is readable even when it sits beside, or in, a denied folder's parent.
    read.extend(existing([work_dir]));
    Policy {
        read,
        write: writable(work_dir),
        deny_network: !allow_network,
        refused: deny_read.to_vec(),
    }
}

/// The policy of a run let out of the confinement of writes (23.5), which neither reads nor writes a denied path
/// (23.8e); the network when the run asks for it.
///
/// With `mounts` of its own, it reads and writes everything, each denied path being covered by a mount before the
/// rules ([`crate::hide`]). Without, it reads and writes what holds nothing denied: it makes nothing directly in a
/// folder that holds a denied one.
pub fn unconfined_policy(deny_read: &[PathBuf], allow_network: bool, mounts: bool) -> Policy {
    let (open, refused) = if mounts {
        (vec![PathBuf::from("/")], deny_read.to_vec())
    } else {
        (readable_except(Path::new("/"), deny_read), Vec::new())
    };
    Policy {
        read: open.clone(),
        write: open,
        deny_network: !allow_network,
        refused,
    }
}

/// The policy of a `strict` run: the system and the working directory, and never the network.
pub fn strict_policy(work_dir: &str) -> Policy {
    let mut read = existing(SYSTEM_READS.iter().copied());
    read.extend(existing([work_dir]));
    Policy {
        read,
        write: writable(work_dir),
        deny_network: true,
        refused: Vec::new(),
    }
}

impl Policy {
    /// Lets the command also write, and read, in `folders` (the ones that are there).
    pub fn allow_writes(&mut self, folders: &[String]) {
        let folders = existing(folders.iter().map(String::as_str));
        self.read.extend(folders.iter().cloned());
        self.write.extend(folders);
    }
}

fn writable(work_dir: &str) -> Vec<PathBuf> {
    let mut write = existing(TEMPORARY.iter().copied());
    if !work_dir.is_empty() {
        write.extend(existing([work_dir]));
    }
    write
}

/// The real paths of the folders a session must not let a command read; one that does not exist is skipped.
pub fn denied_paths(deny_read: &[String]) -> Vec<PathBuf> {
    deny_read
        .iter()
        .filter(|path| !path.is_empty())
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect()
}

/// The arguments that start the helper for `policy`, then `program`, its `args` and the script.
pub fn helper_arguments(
    policy: &Policy,
    program: &str,
    args: &[String],
) -> io::Result<Vec<String>> {
    let policy = serde_json::to_string(policy).map_err(io::Error::other)?;
    let mut words = vec![HELPER.to_owned(), policy, program.to_owned()];
    words.extend(args.iter().cloned());
    Ok(words)
}

/// The helper: confines this process by the policy in `args[0]`, then becomes `args[1]` with the rest as its
/// arguments. Returns only on failure, which the caller reports and exits on.
pub fn run_helper(args: &[String]) -> io::Error {
    let (Some(policy), Some(program)) = (args.first(), args.get(1)) else {
        return io::Error::other("usage: __confined <policy> <program> [args...]");
    };
    let policy: Policy = match serde_json::from_str(policy) {
        Ok(policy) => policy,
        Err(err) => return io::Error::other(format!("the policy is not valid: {err}")),
    };
    if let Err(err) = apply(&policy) {
        return err;
    }
    let mut command = std::process::Command::new(program);
    command.args(args[2..].iter().map(OsString::from));
    command.exec()
}

/// Applies `policy` to this process, for good. Nothing is skipped quietly: a filesystem that the kernel does not
/// enforce is an error.
pub fn apply(policy: &Policy) -> io::Result<()> {
    let refused =
        |what: &str, err: &dyn std::fmt::Display| io::Error::other(format!("{what}: {err}"));
    // First, since Landlock forbids every mount, and its rules are opened on what the mounts leave.
    let plan = crate::hide::plan(&policy.refused, &policy.write);
    if !plan.is_empty() {
        crate::hide::apply(&plan).map_err(|err| {
            refused(
                &format!(
                    "the command did not run: {plan} is kept out of reach and cannot be hidden from it here"
                ),
                &err,
            )
        })?;
    }
    let read = AccessFs::from_read(ABI::V10);
    let mut ruleset = Ruleset::default()
        .handle_access(AccessFs::from_all(ABI::V10))
        .and_then(Ruleset::create)
        .map_err(|err| refused("the filesystem rules could not be created", &err))?
        .add_rules(path_beneath_rules(&policy.read, read))
        .map_err(|err| refused("a read rule could not be added", &err))?
        .add_rules(path_beneath_rules(
            &policy.write,
            AccessFs::from_all(ABI::V10),
        ))
        .map_err(|err| refused("a write rule could not be added", &err))?;
    // The devices a shell opens (`/dev/null`, the terminal, `/dev/urandom`): their files, not the folder's contents.
    ruleset = ruleset
        .add_rules(path_beneath_rules(
            ["/dev"],
            make_bitflags!(AccessFs::{ReadFile | WriteFile | ReadDir | IoctlDev}),
        ))
        .map_err(|err| refused("the device rule could not be added", &err))?;
    if policy.deny_network {
        let program = network_filter()
            .map_err(|err| refused("the network filter could not be built", &err))?;
        seccompiler::apply_filter(&program)
            .map_err(|err| refused("the network filter could not be applied", &err))?;
    }
    let status = ruleset
        .restrict_self()
        .map_err(|err| refused("the filesystem rules could not be applied", &err))?;
    if status.ruleset == RulesetStatus::NotEnforced {
        return Err(io::Error::other("the kernel does not enforce Landlock"));
    }
    Ok(())
}

/// The seccomp filter that refuses the network: `socket()` for IPv4, IPv6 and raw packets fails with `EPERM` (TCP and
/// UDP both), and so does `io_uring`, which can open sockets another way. Everything else is allowed. Local (Unix)
/// sockets are not refused here: Landlock controls those where the kernel can (see [`Support::unix_sockets`]).
fn network_filter() -> Result<BpfProgram, Box<dyn std::error::Error>> {
    let family = |domain: i32| -> Result<SeccompRule, seccompiler::Error> {
        Ok(SeccompRule::new(vec![SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Eq,
            u64::try_from(domain).unwrap_or(u64::MAX),
        )?])?)
    };
    let mut rules = std::collections::BTreeMap::new();
    rules.insert(
        libc::SYS_socket,
        vec![
            family(libc::AF_INET)?,
            family(libc::AF_INET6)?,
            family(libc::AF_PACKET)?,
        ],
    );
    // An empty chain matches every call.
    for call in [
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
    ] {
        rules.insert(call, Vec::new());
    }
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(u32::try_from(libc::EPERM).unwrap_or(1)),
        std::env::consts::ARCH.try_into()?,
    )?;
    Ok(filter.try_into()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caches_replace_what_the_client_said_of_them_and_nothing_else() {
        let named = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        let client = named(&[
            ("HOME", "/home/a"),
            ("XDG_CACHE_HOME", "/home/a/.cache"),
            ("NPM_CONFIG_CACHE", "/home/a/.npm"),
            ("UV_CACHE_DIR", "/home/a/uv"),
            ("GOMODCACHE", "/home/a/mod"),
        ]);
        let expected = named(&[
            ("HOME", "/home/a"),
            ("XDG_CACHE_HOME", "/home/a/.cache"),
            ("npm_config_cache", "/own/npm"),
            ("PIP_CACHE_DIR", "/own/pip"),
            ("UV_CACHE_DIR", "/own/uv"),
            ("GOCACHE", "/own/go-build"),
            ("GOPATH", "/own/go"),
        ]);
        assert_eq!(with_caches(&client, Path::new("/own")), expected);
    }

    fn tree() -> tempfile_dir::Dir {
        let dir = tempfile_dir::Dir::new();
        for path in [
            "home/me/.ssh",
            "home/me/code",
            "home/me/notes",
            "home/other",
            "etc",
        ] {
            std::fs::create_dir_all(dir.path().join(path)).unwrap();
        }
        std::fs::write(dir.path().join("home/me/.bashrc"), "x").unwrap();
        dir
    }

    /// A temporary folder without a dependency for it.
    mod tempfile_dir {
        pub struct Dir(std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                static NEXT: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let path =
                    std::env::temp_dir().join(format!("sandboxd-linux-{}-{n}", std::process::id()));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(std::fs::canonicalize(path).unwrap())
            }
            pub fn path(&self) -> &std::path::Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn everything_but_the_denied_folder_is_readable() {
        let dir = tree();
        let ssh = dir.path().join("home/me/.ssh");
        let mut readable = readable_except(dir.path(), std::slice::from_ref(&ssh));
        readable.sort();
        let mut expected = vec![
            dir.path().join("etc"),
            dir.path().join("home/me/.bashrc"),
            dir.path().join("home/me/code"),
            dir.path().join("home/me/notes"),
            dir.path().join("home/other"),
        ];
        expected.sort();
        assert_eq!(readable, expected);
    }

    #[test]
    fn nothing_denied_means_the_root_itself() {
        let dir = tree();
        assert_eq!(readable_except(dir.path(), &[]), [dir.path().to_path_buf()]);
        let elsewhere = vec![PathBuf::from("/definitely/elsewhere")];
        assert_eq!(
            readable_except(dir.path(), &elsewhere),
            [dir.path().to_path_buf()]
        );
    }

    #[test]
    fn a_denied_root_gives_nothing() {
        let dir = tree();
        assert!(readable_except(dir.path(), &[dir.path().to_path_buf()]).is_empty());
    }

    #[test]
    fn a_link_to_a_denied_folder_is_left_out_and_another_link_is_followed() {
        let dir = tree();
        let ssh = dir.path().join("home/me/.ssh");
        std::os::unix::fs::symlink(&ssh, dir.path().join("home/me/keys")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("home/me"), dir.path().join("home/me/loop"))
            .unwrap();
        std::os::unix::fs::symlink(dir.path().join("etc"), dir.path().join("home/me/config"))
            .unwrap();
        let readable = readable_except(dir.path(), std::slice::from_ref(&ssh));
        assert!(
            !readable
                .iter()
                .any(|path| path.ends_with("keys") || path.ends_with(".ssh")),
            "{readable:?}"
        );
        // The link to a parent of the denied folder would hand it over: left out, and the walk does not loop.
        assert!(
            !readable.contains(&dir.path().join("home/me")),
            "{readable:?}"
        );
        // A link to a harmless folder is granted by its target.
        assert!(
            readable
                .iter()
                .filter(|path| **path == dir.path().join("etc"))
                .count()
                >= 1,
            "{readable:?}"
        );
    }

    #[test]
    fn a_command_let_out_is_kept_from_the_denied_paths_by_mounts_or_by_rules_that_pass_them_by() {
        let dir = tree();
        let ssh = dir.path().join("home/me/.ssh");
        let with = unconfined_policy(std::slice::from_ref(&ssh), true, true);
        assert_eq!(with.read, [PathBuf::from("/")]);
        assert_eq!(with.write, [PathBuf::from("/")]);
        assert_eq!(with.refused, std::slice::from_ref(&ssh));
        assert!(!with.deny_network);

        let without = unconfined_policy(std::slice::from_ref(&ssh), false, false);
        assert!(without.refused.is_empty() && without.deny_network);
        assert_eq!(without.read, without.write);
        // No rule opens the denied folder, nor one that holds it.
        let reaches = |rule: &PathBuf| ssh.starts_with(rule) || rule.starts_with(&ssh);
        assert!(!without.write.iter().any(reaches), "{:?}", without.write);
    }

    #[test]
    fn the_helper_arguments_carry_the_policy_then_the_command() {
        let policy = Policy {
            read: vec!["/usr".into()],
            write: vec!["/tmp".into()],
            deny_network: true,
            refused: vec!["/tmp/kept".into()],
        };
        let words =
            helper_arguments(&policy, "/bin/sh", &["-c".to_owned(), "echo hi".to_owned()]).unwrap();
        assert_eq!(words[0], HELPER);
        assert_eq!(serde_json::from_str::<Policy>(&words[1]).unwrap(), policy);
        assert_eq!(&words[2..], ["/bin/sh", "-c", "echo hi"]);
    }

    #[test]
    fn a_strict_policy_never_has_the_network_and_a_project_one_follows_the_run() {
        assert!(strict_policy("/tmp").deny_network);
        assert!(project_policy("/tmp", &[], false).deny_network);
        assert!(!project_policy("/tmp", &[], true).deny_network);
    }
}
