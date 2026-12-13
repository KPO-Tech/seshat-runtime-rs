//! A refused path inside a folder a command may write (23.8b). Landlock only adds rights, so no rule takes it back out
//! of that folder: before Landlock, the helper covers it by a mount in a namespace of its own, which only this command
//! and what it starts can see. Landlock then forbids any further change of the mounts.
//!
//! The helper is a process of one thread that becomes the command: everything here applies to it alone.

use std::ffi::CString;
use std::fmt;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

/// The first argument of the sidecar started to say whether a command can have mounts of its own here.
pub const PROBE: &str = "__mounts";

/// Where an empty file with no rights is made for the length of the setup, in a file system of its own: the first of
/// these that holds nothing to hide.
const SCRATCH: &[&str] = &["/dev/shm", "/var/tmp", "/tmp"];

/// What a mount made here never allows.
const NOTHING_RUNS: libc::c_ulong = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;

/// What root gives up once the mounts are made: the first reads files by their handle, whatever covers them, the second
/// undoes mounts.
const CAP_DAC_READ_SEARCH: u32 = 2;
const CAP_SYS_ADMIN: u32 = 21;

/// What has to be mounted for one command.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Folders to mount on themselves, outermost first: a command cannot rename or remove one.
    held: Vec<PathBuf>,
    /// The refused paths to cover.
    covered: Vec<PathBuf>,
}

impl Plan {
    /// Whether Landlock alone keeps every refused path out of reach.
    pub fn is_empty(&self) -> bool {
        self.covered.is_empty()
    }
}

/// The paths to cover, as a person reads them.
impl fmt::Display for Plan {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (place, path) in self.covered.iter().enumerate() {
            let before = if place == 0 { "" } else { ", " };
            write!(to, "{before}`{}`", path.display())?;
        }
        Ok(())
    }
}

/// The refused paths a rule of `writable` would give back, being inside one or holding one, and the folders between the
/// outermost writable one and each of them. Both lists hold real paths.
pub fn plan(refused: &[PathBuf], writable: &[PathBuf]) -> Plan {
    let mut covered: Vec<&PathBuf> = refused
        .iter()
        .filter(|path| {
            writable
                .iter()
                .any(|folder| path.starts_with(folder) || folder.starts_with(path))
        })
        .collect();
    covered.sort();
    covered.dedup();
    // A refused path inside another goes out of sight with it. Sorted, a folder comes before what it holds.
    let mut outermost: Vec<PathBuf> = Vec::new();
    for path in covered {
        if !outermost.iter().any(|other| path.starts_with(other)) {
            outermost.push(path.clone());
        }
    }
    let mut held: Vec<PathBuf> = Vec::new();
    for path in &outermost {
        let Some(top) = writable
            .iter()
            .filter(|folder| path.starts_with(folder) && *folder != path)
            .min_by_key(|folder| folder.components().count())
        else {
            continue;
        };
        held.extend(
            path.ancestors()
                .skip(1)
                .take_while(|folder| folder != top)
                .map(Path::to_path_buf),
        );
    }
    held.sort();
    held.dedup();
    Plan {
        held,
        covered: outermost,
    }
}

/// Tries what [`apply`] needs: a namespace of mounts, kept to itself, with a file system in it. It leaves this process
/// in that namespace, good for nothing else: the sidecar starts one for it ([`possible`]).
pub fn try_own() -> io::Result<()> {
    enter_namespace()?;
    let private = libc::MS_REC | libc::MS_PRIVATE;
    mount(None, Path::new("/"), None, private, None)?;
    let folder = SCRATCH
        .iter()
        .map(Path::new)
        .find(|folder| folder.is_dir())
        .ok_or_else(|| io::Error::other("no folder to try a mount on"))?;
    mount(
        Some(Path::new("tmpfs")),
        folder,
        Some("tmpfs"),
        NOTHING_RUNS,
        Some("mode=700,size=4k"),
    )
}

/// Whether this system lets a command have mounts of its own, tried in a process started for it.
pub fn possible() -> bool {
    std::env::current_exe()
        .and_then(|itself| {
            std::process::Command::new(itself)
                .arg(PROBE)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
        })
        .is_ok_and(|status| status.success())
}

/// Hides what `plan` names from this process and everything it starts. An error leaves the process unfit to run the
/// command: some of the mounts may be there and others not.
pub fn apply(plan: &Plan) -> io::Result<()> {
    let here = std::env::current_dir()?;
    let privileged = enter_namespace().map_err(|err| {
        said(
            "this system does not let a program have mounts of its own (unprivileged user namespaces are off)",
            &err,
        )
    })?;
    mount(
        None,
        Path::new("/"),
        None,
        libc::MS_REC | libc::MS_PRIVATE,
        None,
    )
    .map_err(|err| said("the mounts could not be kept to this command", &err))?;
    let (files, folders): (Vec<&PathBuf>, Vec<&PathBuf>) =
        plan.covered.iter().partition(|path| !path.is_dir());
    let nothing = if files.is_empty() {
        None
    } else {
        Some(Nothing::make(plan)?)
    };
    for folder in &plan.held {
        mount(
            Some(folder),
            folder,
            None,
            libc::MS_BIND | libc::MS_REC,
            None,
        )
        .map_err(|err| said(&format!("{} could not be held", folder.display()), &err))?;
    }
    for folder in folders {
        mount(
            Some(Path::new("tmpfs")),
            folder,
            Some("tmpfs"),
            libc::MS_RDONLY | NOTHING_RUNS,
            Some("mode=000,size=4k"),
        )
        .map_err(|err| said(&format!("{} could not be covered", folder.display()), &err))?;
    }
    if let Some(nothing) = &nothing {
        for file in files {
            let covered =
                |err: io::Error| said(&format!("{} could not be covered", file.display()), &err);
            mount(Some(&nothing.file), file, None, libc::MS_BIND, None).map_err(covered)?;
            let read_only = libc::MS_BIND | libc::MS_REMOUNT | libc::MS_RDONLY | NOTHING_RUNS;
            mount(None, file, None, read_only, None).map_err(covered)?;
        }
    }
    if let Some(nothing) = nothing {
        nothing.leave()?;
    }
    // A working directory entered before the mounts is beneath them, and sees what they cover.
    std::env::set_current_dir(&here)
        .map_err(|err| said("the working directory could not be entered again", &err))?;
    if privileged {
        give_up(&[CAP_DAC_READ_SEARCH, CAP_SYS_ADMIN])
            .map_err(|err| said("the capabilities could not be given up", &err))?;
    }
    Ok(())
}

fn said(what: &str, err: &dyn std::fmt::Display) -> io::Error {
    io::Error::other(format!("{what}: {err}"))
}

/// A mount namespace of this process's own, with a user namespace around it for who may not have one otherwise, in which
/// the person is themselves. Says whether the process had the right already, as root does.
fn enter_namespace() -> io::Result<bool> {
    if unshare(libc::CLONE_NEWNS).is_ok() {
        return Ok(true);
    }
    // The owner of `/proc/self` is this process's effective user and group.
    let own = std::fs::metadata("/proc/self")?;
    unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS)?;
    std::fs::write("/proc/self/setgroups", "deny")?;
    std::fs::write("/proc/self/uid_map", format!("{0} {0} 1", own.uid()))?;
    std::fs::write("/proc/self/gid_map", format!("{0} {0} 1", own.gid()))?;
    Ok(false)
}

/// The empty file with no rights that covers refused files, on a file system of its own for the length of the setup.
struct Nothing {
    folder: PathBuf,
    file: PathBuf,
}

impl Nothing {
    fn make(plan: &Plan) -> io::Result<Self> {
        let folder = SCRATCH
            .iter()
            .map(Path::new)
            .find(|folder| {
                folder.is_dir()
                    && !plan
                        .covered
                        .iter()
                        .any(|path| path.starts_with(folder) || folder.starts_with(path))
            })
            .ok_or_else(|| io::Error::other("no folder to cover a refused file from"))?;
        let failed = |err: io::Error| said("no file to cover a refused one with", &err);
        mount(
            Some(Path::new("tmpfs")),
            folder,
            Some("tmpfs"),
            NOTHING_RUNS,
            Some("mode=700,size=4k"),
        )
        .map_err(failed)?;
        let file = folder.join("nothing");
        std::fs::File::create(&file)
            .and_then(|made| made.set_permissions(std::fs::Permissions::from_mode(0o000)))
            .map_err(failed)?;
        Ok(Self {
            folder: folder.to_path_buf(),
            file,
        })
    }

    /// Takes the file system away; what the file covers stays covered.
    fn leave(self) -> io::Result<()> {
        let folder = c_path(&self.folder)?;
        // SAFETY: `umount2` reads the NUL-terminated path, which lives until it returns.
        #[allow(unsafe_code)]
        let done = unsafe { libc::umount2(folder.as_ptr(), libc::MNT_DETACH) };
        result(done).map_err(|err| said("the setup's own folder could not be taken away", &err))
    }
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

fn result(done: libc::c_int) -> io::Result<()> {
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn unshare(flags: libc::c_int) -> io::Result<()> {
    // SAFETY: `unshare` takes flags only. The helper has one thread, which a new user namespace requires.
    #[allow(unsafe_code)]
    let done = unsafe { libc::unshare(flags) };
    result(done)
}

/// `mount(2)`: `source` onto `target`, of type `kind`, with the file system's own options in `data`.
fn mount(
    source: Option<&Path>,
    target: &Path,
    kind: Option<&str>,
    flags: libc::c_ulong,
    data: Option<&str>,
) -> io::Result<()> {
    let source = source.map(c_path).transpose()?;
    let target = c_path(target)?;
    let kind = kind.map(CString::new).transpose()?;
    let data = data.map(CString::new).transpose()?;
    let of = |text: &Option<CString>| text.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
    // SAFETY: every pointer is null or a NUL-terminated string that lives until `mount` returns, which keeps none.
    #[allow(unsafe_code)]
    let done = unsafe {
        libc::mount(
            of(&source),
            target.as_ptr(),
            of(&kind),
            flags,
            of(&data).cast(),
        )
    };
    result(done)
}

/// The header and one half of the sets of `capget(2)`, as the kernel reads them (version 3: two halves of 32 bits).
#[repr(C)]
struct CapabilityHeader {
    version: u32,
    pid: libc::c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CapabilitySets {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

const CAPABILITY_VERSION_3: u32 = 0x2008_0522;

/// Keeps `capabilities` from the command, for good: out of the bounding set, which limits what a program gets when it
/// starts, and of the inheritable one, which root gets back whatever the bounding set says.
fn give_up(capabilities: &[u32]) -> io::Result<()> {
    for capability in capabilities {
        let (capability, unused) = (libc::c_ulong::from(*capability), libc::c_ulong::from(0_u32));
        // SAFETY: this `prctl` takes numbers only.
        #[allow(unsafe_code)]
        let done =
            unsafe { libc::prctl(libc::PR_CAPBSET_DROP, capability, unused, unused, unused) };
        result(done)?;
    }
    let mut header = CapabilityHeader {
        version: CAPABILITY_VERSION_3,
        pid: 0,
    };
    let mut sets = [CapabilitySets::default(); 2];
    // SAFETY: the header and the two halves are laid out as version 3 reads and writes them, and outlive the call.
    #[allow(unsafe_code)]
    let done = unsafe { libc::syscall(libc::SYS_capget, &mut header, sets.as_mut_ptr()) };
    if done != 0 {
        return Err(io::Error::last_os_error());
    }
    for capability in capabilities {
        let (half, bit) = ((capability / 32) as usize, capability % 32);
        if let Some(half) = sets.get_mut(half) {
            half.inheritable &= !(1 << bit);
        }
    }
    // SAFETY: as above; `capset` only reads them.
    #[allow(unsafe_code)]
    let done = unsafe { libc::syscall(libc::SYS_capset, &header, sets.as_ptr()) };
    if done != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn nothing_is_mounted_when_no_writable_folder_touches_a_refused_path() {
        let refused = paths(&["/home/me/.ssh", "/tmpfile"]);
        assert!(plan(&refused, &paths(&["/home/me/code", "/tmp"])).is_empty());
        assert!(plan(&[], &paths(&["/tmp"])).is_empty());
    }

    #[test]
    fn a_refused_path_inside_a_writable_folder_is_covered_and_its_way_held() {
        let planned = plan(
            &paths(&["/home/me/code/a/b/kept", "/home/me/code/token"]),
            &paths(&["/tmp", "/home/me/code"]),
        );
        assert_eq!(
            planned.covered,
            paths(&["/home/me/code/a/b/kept", "/home/me/code/token"])
        );
        // The project itself cannot be renamed by a command: its parent is not writable.
        assert_eq!(
            planned.held,
            paths(&["/home/me/code/a", "/home/me/code/a/b"])
        );
    }

    #[test]
    fn the_way_is_held_from_the_outermost_writable_folder() {
        let planned = plan(
            &paths(&["/tmp/x/project/kept"]),
            &paths(&["/tmp/x/project", "/tmp"]),
        );
        assert_eq!(planned.held, paths(&["/tmp/x", "/tmp/x/project"]));
    }

    #[test]
    fn a_refused_folder_holding_a_writable_one_is_covered_and_what_is_inside_goes_with_it() {
        let planned = plan(
            &paths(&["/var/tmp/a", "/var", "/var"]),
            &paths(&["/var/tmp"]),
        );
        assert_eq!(planned.covered, paths(&["/var"]));
        assert!(planned.held.is_empty(), "{:?}", planned.held);
    }
}
