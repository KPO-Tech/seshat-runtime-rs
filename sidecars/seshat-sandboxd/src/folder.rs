//! Whether the sandbox can work in a folder, and the repair of one whose rights are another account's (23.1).
//!
//! The `project` profile of Windows marks the folder it writes in, which needs the right to change the folder's label
//! or its rights. A folder made by another account may give the person neither. The repair adds one entry giving that
//! right back, through Windows' own administrator prompt.
//!
//! **Nothing of this program runs elevated.** It lives in a folder the person can write, so an elevated copy of it
//! would be whatever last replaced it. What is started elevated is `icacls` from Windows' system folder, with a folder
//! this module has checked and holds open, so that it cannot be swapped while the person answers the prompt.

#[cfg(not(windows))]
use std::io;
use std::path::Path;

use serde::Serialize;

/// What a folder lets the sandbox do.
// Only Windows needs rights to mark a folder: elsewhere a folder is never in need of a repair.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "reason", rename_all = "snake_case")]
pub enum State {
    /// Commands can be confined to it.
    Ready,
    /// The person's account may not change its rights: a repair can give that back.
    NeedsRepair(String),
    /// Nothing will make it work: it is not there, is no folder, or is too wide to confine anything.
    Refused(String),
}

/// What came of a repair.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Repair {
    /// The folder can be used.
    Repaired,
    /// The person refused the administrator prompt: nothing changed.
    Declined,
}

/// What `dir` lets the sandbox do. Nothing is written.
pub fn check(dir: &Path) -> State {
    let metadata = match std::fs::metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) => return State::Refused(format!("it cannot be read: {error}")),
    };
    if !metadata.is_dir() {
        return State::Refused("it is not a folder".to_string());
    }
    check_rights(dir)
}

/// Landlock marks nothing on the disk: a folder that is there is ready.
#[cfg(not(windows))]
fn check_rights(_dir: &Path) -> State {
    State::Ready
}

/// Whether the folder is marked for the sandbox: where nothing is marked, every folder is.
#[cfg(not(windows))]
pub fn prepared(_dir: &Path) -> bool {
    true
}

/// Takes the mark off a folder: nothing is marked here.
#[cfg(not(windows))]
pub fn release(_dir: &Path, _kept: &[std::path::PathBuf], _entry: bool) -> io::Result<()> {
    Ok(())
}

/// Marks the folder and what it holds: nothing to do here, and no entry added.
#[cfg(not(windows))]
pub fn prepare(_dir: &Path) -> io::Result<bool> {
    Ok(false)
}

/// Marks the folder by itself: nothing to do here either.
#[cfg(not(windows))]
pub fn prepare_alone(_dir: &Path) -> io::Result<bool> {
    Ok(false)
}

/// Nothing is marked here, so no folder is prepared in parts.
#[cfg(not(windows))]
pub fn plan(_dir: &Path) -> io::Result<crate::plan::Plan> {
    Ok(crate::plan::Plan::default())
}

#[cfg(not(windows))]
pub fn repair(_dir: &Path) -> io::Result<Repair> {
    Err(io::Error::other(
        "there is nothing to repair on this system",
    ))
}

#[cfg(not(windows))]
pub fn unrepair(_dir: &Path) -> io::Result<()> {
    Err(io::Error::other("nothing was ever repaired on this system"))
}

/// Whether the folder carries the sandbox's mark.
#[cfg(windows)]
pub fn prepared(dir: &Path) -> bool {
    crate::project::is_marked(dir)
}

/// Marks the folder and all it holds, what was moved into it included. Whether it had to give the account an entry.
#[cfg(windows)]
pub fn prepare(dir: &Path) -> std::io::Result<bool> {
    crate::project::mark(dir)
}

/// Marks the folder and its own files, handing nothing down to its folders. Whether it had to give the account an
/// entry.
#[cfg(windows)]
pub fn prepare_alone(dir: &Path) -> std::io::Result<bool> {
    crate::project::mark_alone(dir)
}

/// How the folder is prepared in parts.
#[cfg(windows)]
pub fn plan(dir: &Path) -> std::io::Result<crate::plan::Plan> {
    crate::plan::plan(dir)
}

/// Takes the mark off the folder and all it holds, but for the `kept` folders inside it; with `entry`, the entry
/// marking added for the account too.
#[cfg(windows)]
pub fn release(dir: &Path, kept: &[std::path::PathBuf], entry: bool) -> std::io::Result<()> {
    crate::project::release(dir, kept)?;
    if entry {
        // The entry is what lets the account change rights here: no guard may need it afterwards (23.8m).
        for folder in std::iter::once(dir).chain(kept.iter().map(std::path::PathBuf::as_path)) {
            crate::project::complete_guard(folder)?;
        }
        crate::project::remove_entry(dir)?;
    }
    Ok(())
}

#[cfg(windows)]
pub use windows::{repair, unrepair};

#[cfg(windows)]
use windows::check_rights;

#[cfg(windows)]
mod windows {
    // The administrator prompt is reached through a Windows function exposed only to C. Every `unsafe` block states
    // what it relies on.
    #![allow(unsafe_code)]

    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::ptr;

    use super::{Repair, State};
    use crate::appcontainer::wide;
    use crate::project::{token_user_sid_string, too_wide};

    const WRITE_DAC: u32 = 0x0004_0000;
    const WRITE_OWNER: u32 = 0x0008_0000;
    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_SHARE_DELETE: u32 = 0x4;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x40;
    const SEE_MASK_NOASYNC: u32 = 0x100;
    const SW_HIDE: i32 = 0;
    /// The person closed the administrator prompt, or answered no.
    const ERROR_CANCELLED: i32 = 1223;
    const INFINITE: u32 = u32::MAX;
    const WAIT_OBJECT_0: u32 = 0;

    /// `SHELLEXECUTEINFOW`, in the order Windows declares it.
    #[repr(C)]
    struct ShellExecuteInfo {
        size: u32,
        mask: u32,
        window: *mut c_void,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
        instance: *mut c_void,
        id_list: *mut c_void,
        class: *const u16,
        class_key: *mut c_void,
        hot_key: u32,
        icon: *mut c_void,
        process: *mut c_void,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
        fn GetVolumePathNameW(file: *const u16, root: *mut u16, size: u32) -> i32;
        fn GetVolumeInformationW(
            root: *const u16,
            name: *mut u16,
            name_size: u32,
            serial: *mut u32,
            component: *mut u32,
            flags: *mut u32,
            filesystem: *mut u16,
            filesystem_size: u32,
        ) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
    }

    /// Whether `dir` can be opened asking for `access`: what the account holds, without using it.
    fn may(dir: &Path, access: u32) -> bool {
        OpenOptions::new()
            .access_mode(access)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)
            .is_ok()
    }

    pub(super) fn check_rights(dir: &Path) -> State {
        if !holds_rights(dir) {
            return State::Refused(
                "its drive keeps no rights on files (exFAT, FAT, some network shares), so commands cannot be \
                 confined there: keep the project on an NTFS drive, or approve each command to run outside the sandbox"
                    .to_string(),
            );
        }
        if too_wide(dir) {
            return State::Refused(
                "it holds a whole drive or the user's profile, so nothing would be confined"
                    .to_string(),
            );
        }
        // The grant marks the folder, and when it may not, first gives itself that right: either is enough.
        if may(dir, WRITE_OWNER) || may(dir, WRITE_DAC) {
            return State::Ready;
        }
        State::NeedsRepair(
            "your account may not change this folder's rights: another account or program owns it"
                .to_string(),
        )
    }

    /// Whether the drive of `dir` keeps access rights on its files: what the sandbox is made of. One that cannot say is
    /// taken to, so that the rights themselves answer.
    pub(crate) fn holds_rights(dir: &Path) -> bool {
        const FILE_PERSISTENT_ACLS: u32 = 0x8;
        let name = wide(&dir.display().to_string());
        let mut root = [0u16; 261];
        // SAFETY: `name` is NUL-terminated, and the buffer is writable for the length given.
        if unsafe { GetVolumePathNameW(name.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0 {
            return true;
        }
        let mut flags = 0;
        // SAFETY: `root` was filled and terminated by the call above; only the flags are asked, the other outputs are
        // documented as optional.
        let known = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut flags,
                ptr::null_mut(),
                0,
            )
        };
        known == 0 || flags & FILE_PERSISTENT_ACLS != 0
    }

    /// The path as programs write it, without the `\\?\` that `canonicalize` puts in front of a drive's.
    fn plain(path: &Path) -> PathBuf {
        let text = path.display().to_string();
        match text.strip_prefix(r"\\?\") {
            Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
            _ => path.to_path_buf(),
        }
    }

    /// Windows' own folder of programs, asked of Windows rather than read from a variable a person could set.
    fn system_folder() -> io::Result<PathBuf> {
        let mut buffer = [0u16; 260];
        // SAFETY: the buffer is writable for the length given.
        let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
        if length == 0 || length as usize >= buffer.len() {
            return Err(io::Error::last_os_error());
        }
        Ok(PathBuf::from(String::from_utf16_lossy(
            &buffer[..length as usize],
        )))
    }

    /// The folder to repair as it really is, or why it is not one to repair: the system's folders and what they hold,
    /// the folder of all profiles and a profile itself, a drive, and anything reached through a link.
    fn repairable(dir: &Path, system: &Path) -> Result<PathBuf, String> {
        if !dir.is_absolute() {
            return Err("the folder must be named from its drive".to_string());
        }
        let real = dir
            .canonicalize()
            .map(|real| plain(&real))
            .map_err(|error| format!("it cannot be read: {error}"))?;
        let lower = |path: &Path| PathBuf::from(path.display().to_string().to_lowercase());
        let named = lower(&plain(dir));
        // Components, so that a trailing separator is no difference.
        if lower(&real).components().ne(named.components()) {
            return Err(
                "it is reached through a link or a junction: repair the folder it leads to"
                    .to_string(),
            );
        }
        let real_lower = lower(&real);
        let Some(parent) = real_lower.parent() else {
            return Err("it is a whole drive".to_string());
        };
        // `<drive>\Windows\System32` says on which drive the system's folders are.
        let drive = system
            .ancestors()
            .last()
            .ok_or_else(|| "the system's drive is unknown".to_string())?;
        for name in [
            "Windows",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
        ] {
            if real_lower.starts_with(lower(&drive.join(name))) {
                return Err(format!("it is, or is inside, {name}"));
            }
        }
        let users = lower(&drive.join("Users"));
        if real_lower == users || parent == users || too_wide(&real) {
            return Err("it holds the profiles of this computer's accounts".to_string());
        }
        Ok(real)
    }

    /// Holds `dir` so that it is neither renamed, removed nor replaced while the handle lives, and refuses a link.
    /// The handle asks to list the folder: Windows checks what others may share only against a handle that reads or
    /// writes, so one that asks for attributes alone holds nothing.
    fn hold(dir: &Path) -> io::Result<File> {
        let held = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)?;
        if held.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("it is a link or a junction"));
        }
        Ok(held)
    }

    /// The arguments of the one change a repair makes: full control for `account`, inherited by what the folder holds.
    /// `/L` keeps `icacls` on the folder itself should it be a link.
    fn grant_line(dir: &Path, account: &str) -> io::Result<String> {
        let dir = dir.display().to_string();
        // A Windows name holds no quote; a trailing backslash would escape the closing one.
        if dir.contains('"') || dir.ends_with('\\') {
            return Err(io::Error::other("the folder's name cannot be passed on"));
        }
        let known = account.starts_with("S-1-")
            && account[2..].chars().all(|c| c.is_ascii_digit() || c == '-');
        if !known {
            return Err(io::Error::other("the account's identifier is not one"));
        }
        Ok(format!("\"{dir}\" /grant *{account}:(OI)(CI)F /L /Q"))
    }

    /// Starts `program` through the administrator prompt and waits for it: its exit code, or `None` when the person
    /// refused.
    fn elevated(program: &Path, parameters: &str) -> io::Result<Option<u32>> {
        let verb = wide("runas");
        let file = wide(&program.display().to_string());
        let parameters = wide(parameters);
        let mut info = ShellExecuteInfo {
            size: std::mem::size_of::<ShellExecuteInfo>() as u32,
            mask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            window: ptr::null_mut(),
            verb: verb.as_ptr(),
            file: file.as_ptr(),
            parameters: parameters.as_ptr(),
            directory: ptr::null(),
            show: SW_HIDE,
            instance: ptr::null_mut(),
            id_list: ptr::null_mut(),
            class: ptr::null(),
            class_key: ptr::null_mut(),
            hot_key: 0,
            icon: ptr::null_mut(),
            process: ptr::null_mut(),
        };
        // SAFETY: the structure has its size, and every string it points at is NUL-terminated and outlives the call.
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_CANCELLED) {
                Ok(None)
            } else {
                Err(error)
            };
        }
        if info.process.is_null() {
            return Err(io::Error::other("the program did not start"));
        }
        // SAFETY: `SEE_MASK_NOCLOSEPROCESS` hands this process the handle, which nothing else closes.
        let process = unsafe { OwnedHandle::from_raw_handle(info.process) };
        // SAFETY: the handle is owned and valid.
        if unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        let mut code = 0;
        // SAFETY: the handle is valid and `code` is one DWORD.
        if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(code))
    }

    /// Gives the person's account the right to change `dir`'s rights, asking Windows' administrator prompt. A folder
    /// that is ready is left as it is.
    pub fn repair(dir: &Path) -> io::Result<Repair> {
        match super::check(dir) {
            State::Ready => return Ok(Repair::Repaired),
            State::Refused(reason) => return Err(io::Error::other(reason)),
            State::NeedsRepair(_) => {}
        }
        let system = system_folder()?;
        let real = repairable(dir, &system).map_err(io::Error::other)?;
        let line = grant_line(&real, &token_user_sid_string()?)?;
        let held = hold(&real)?;
        let answered = elevated(&system.join("icacls.exe"), &line)?;
        drop(held);
        match answered {
            None => Ok(Repair::Declined),
            Some(0) => match super::check(&real) {
                State::Ready => Ok(Repair::Repaired),
                State::NeedsRepair(reason) | State::Refused(reason) => Err(io::Error::other(
                    format!("the folder is still not usable: {reason}"),
                )),
            },
            Some(code) => Err(io::Error::other(format!(
                "Windows could not change the folder's rights (icacls ended with {code})"
            ))),
        }
    }

    /// Takes a repair back: the folder is marked as it was found, then the account's entry is removed. The entry itself
    /// allows both, so no administrator is asked.
    pub fn unrepair(dir: &Path) -> io::Result<()> {
        let system = system_folder()?;
        let real = repairable(dir, &system).map_err(io::Error::other)?;
        let account = format!("*{}", token_user_sid_string()?);
        let held = hold(&real)?;
        // Taking the account's entries off must leave no guard that needs them (23.8m).
        crate::project::complete_guard(&real)?;
        for arguments in [
            ["/setintegritylevel", "(OI)(CI)medium"],
            ["/remove:g", account.as_str()],
        ] {
            let output = Command::new(system.join("icacls.exe"))
                .arg(&real)
                .args(arguments)
                .args(["/L", "/Q"])
                .stdin(Stdio::null())
                .output()?;
            if !output.status.success() {
                return Err(io::Error::other(format!(
                    "the folder's rights could not be put back: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        drop(held);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use std::fs;
        use std::sync::atomic::{AtomicU32, Ordering};

        use super::*;
        use crate::folder::check;

        static NEXT: AtomicU32 = AtomicU32::new(0);

        /// A folder under the user's profile, removed afterwards.
        struct Dir(PathBuf);

        impl Dir {
            fn new(tag: &str) -> Self {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let home = std::env::var_os("USERPROFILE").expect("USERPROFILE");
                let path = Path::new(&home).join(format!(
                    "seshat-sandboxd-folder-{}-{tag}-{n}",
                    std::process::id()
                ));
                fs::create_dir_all(&path).expect("create test dir");
                Self(path)
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        fn icacls(dir: &Path, arguments: &[&str]) -> String {
            let output = Command::new("icacls")
                .arg(dir)
                .args(arguments)
                .stdin(Stdio::null())
                .output()
                .expect("icacls");
            assert!(output.status.success(), "icacls {arguments:?}");
            String::from_utf8_lossy(&output.stdout).into_owned()
        }

        #[test]
        fn a_folder_of_the_persons_is_ready_and_a_missing_one_a_file_or_a_drive_is_refused() {
            let dir = Dir::new("ready");
            assert_eq!(check(&dir.0), State::Ready);
            // Ready already: a repair asks nothing.
            assert_eq!(repair(&dir.0).expect("nothing to do"), Repair::Repaired);
            let file = dir.0.join("a.txt");
            fs::write(&file, "x").expect("write");
            let drive = dir.0.ancestors().last().expect("the drive").to_path_buf();
            for refused in [dir.0.join("missing"), file, drive] {
                assert!(
                    matches!(check(&refused), State::Refused(_)),
                    "{}",
                    refused.display()
                );
                assert!(repair(&refused).is_err(), "{}", refused.display());
            }
        }

        /// The state is read from what the account may do. `repair` is not called here: it would open the
        /// administrator prompt.
        #[test]
        fn a_folder_whose_rights_may_not_be_changed_needs_a_repair() {
            // An elevated run holds the privileges this folder withholds.
            if crate::project::ProjectIdentity::create("S-1-5-21-1-2-3-4")
                .expect("identity")
                .elevated()
            {
                return;
            }
            let dir = Dir::new("needs");
            let user = token_user_sid_string().expect("the user");
            icacls(
                &dir.0,
                &[
                    "/inheritance:r",
                    "/grant",
                    "*S-1-3-4:(OI)(CI)M",
                    "/grant",
                    &format!("*{user}:(OI)(CI)M"),
                    "/Q",
                ],
            );
            assert!(matches!(check(&dir.0), State::NeedsRepair(_)));
        }

        #[test]
        fn only_a_folder_of_the_persons_own_kind_is_repaired() {
            let system = system_folder().expect("the system folder");
            let drive = system.ancestors().last().expect("the drive");
            let home = PathBuf::from(std::env::var_os("USERPROFILE").expect("USERPROFILE"));
            for refused in [
                drive.to_path_buf(),
                drive.join("Windows"),
                system.clone(),
                drive.join("Program Files"),
                drive.join("ProgramData"),
                drive.join("Users"),
                home.clone(),
            ] {
                assert!(
                    repairable(&refused, &system).is_err(),
                    "{}",
                    refused.display()
                );
            }
            let dir = Dir::new("ok");
            let real = repairable(&dir.0, &system).expect("a folder in the profile");
            assert_eq!(
                real.display().to_string().to_lowercase(),
                dir.0.display().to_string().to_lowercase()
            );
            assert!(repairable(Path::new("relative"), &system).is_err());

            // A junction to a folder of the system: refused by what it leads to, never followed.
            let link = dir.0.join("link");
            let made = Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(drive.join("Windows"))
                .stdin(Stdio::null())
                .output()
                .expect("mklink");
            assert!(made.status.success(), "mklink /J");
            assert!(repairable(&link, &system).is_err());
            assert!(hold(&link).is_err());
            // The junction alone is removed, not what it leads to.
            fs::remove_dir(&link).expect("remove the junction");
        }

        #[test]
        fn a_held_folder_cannot_be_swapped_and_the_change_names_one_account() {
            let dir = Dir::new("held");
            let inner = dir.0.join("inner");
            fs::create_dir(&inner).expect("inner");
            let held = hold(&inner).expect("hold");
            assert!(fs::rename(&inner, dir.0.join("moved")).is_err());
            assert!(fs::remove_dir(&inner).is_err());
            drop(held);
            fs::rename(&inner, dir.0.join("moved")).expect("free again");

            let line = grant_line(Path::new(r"D:\a project"), "S-1-5-21-1-2-3-1001").expect("line");
            assert_eq!(
                line,
                r#""D:\a project" /grant *S-1-5-21-1-2-3-1001:(OI)(CI)F /L /Q"#
            );
            assert!(grant_line(Path::new(r"D:\x\"), "S-1-5-21-1").is_err());
            for account in ["Everyone", "S-1-5-21-1 /T", ""] {
                assert!(
                    grant_line(Path::new(r"D:\x"), account).is_err(),
                    "{account}"
                );
            }
        }

        #[test]
        fn undoing_a_repair_removes_the_accounts_entry_and_the_mark() {
            let dir = Dir::new("undo");
            let user = token_user_sid_string().expect("the user");
            // What a repair and a first command leave: the entry, then the folder marked low.
            icacls(&dir.0, &["/grant", &format!("*{user}:(OI)(CI)F"), "/Q"]);
            icacls(&dir.0, &["/setintegritylevel", "(OI)(CI)low", "/Q"]);
            let explicit = |listing: &str| {
                listing
                    .lines()
                    .filter(|line| line.contains("(OI)(CI)(F)") && !line.contains("(I)"))
                    .count()
            };
            let before = explicit(&icacls(&dir.0, &[]));
            unrepair(&dir.0).expect("undo");
            let after = icacls(&dir.0, &[]);
            assert_eq!(explicit(&after), before - 1, "{after}");
            assert!(!after.contains("Low "), "{after}");
        }
    }
}
