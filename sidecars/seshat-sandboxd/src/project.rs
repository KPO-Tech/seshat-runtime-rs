//! The `project` profile: an identity a real project can work under.
//!
//! The AppContainer in `appcontainer.rs` refuses reads of the leading directories
//! of a path, and that stops `git init`, `npm install` and running a Node script.
//! This identity keeps those working, without elevation: a restricted token of the
//! same user, at low integrity. A write needs the target to be labelled low, so the
//! working directory is, and nothing else is. See
//! [`docs/spike-windows-project-profile.md`](../../../docs/spike-windows-project-profile.md)
//! for the measurements, and ADR-0002 for why both profiles exist.
//!
//! What it does not do, and `Confinement::reasons` says so: confine reads, close the
//! network, or keep the command away from what DPAPI decrypts for this user.
//!
//! Named folders can still be kept from it. The restricted token carries a capability
//! SID the user's own token does not, so a deny ACE on that SID refuses the command
//! and leaves the user unaffected. It denies `FILE_READ_DATA` alone: `stat` keeps
//! working, so a workspace below a protected folder still runs its tools.

// Windows exposes these APIs only as C functions. Every `unsafe` block states what
// it relies on, and the workspace keeps `unsafe_code = deny` everywhere else.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;

use crate::appcontainer::{
    launch_in_job, wide, ProcessInformation, StartupInfo, CREATE_NO_WINDOW, LAUNCH_FLAGS,
};
use crate::process::Process;

const TOKEN_ALL_ACCESS: u32 = 0x000F_01FF;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER: i32 = 1;
const TOKEN_ELEVATION: i32 = 20;
const TOKEN_INTEGRITY_LEVEL: i32 = 25;
const TOKEN_LOGON_SID: i32 = 28;
const DISABLE_MAX_PRIVILEGE: u32 = 0x01;
const LUA_TOKEN: u32 = 0x04;
const SE_GROUP_INTEGRITY: u32 = 0x20;
const LOW_INTEGRITY_SID: &str = "S-1-16-4096";
/// Everyone, Users, Authenticated Users, Interactive: what the ACLs of a stock
/// machine grant reading through. Without them the restricted check fails on
/// `C:\Program Files` and on a data volume.
const RESTRICTING_WELL_KNOWN: [&str; 4] = ["S-1-1-0", "S-1-5-32-545", "S-1-5-11", "S-1-5-4"];

const SE_FILE_OBJECT: i32 = 1;
const DACL_SECURITY_INFORMATION: u32 = 0x4;
/// Written with the rights: what is inherited is worked out again from the folder above.
const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
const LABEL_SECURITY_INFORMATION: u32 = 0x10;
const SYSTEM_MANDATORY_LABEL_ACE_TYPE: u8 = 0x11;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;
const INHERITED_ACE: u8 = 0x10;
const OBJECT_INHERIT_ACE: u8 = 0x1;
const CONTAINER_INHERIT_ACE: u8 = 0x2;
const FILE_READ_DATA: u32 = 0x1;
/// On a folder: removing or renaming what it holds, by the folder's right and not the object's.
const FILE_DELETE_CHILD: u32 = 0x40;
const ACL_SIZE_INFORMATION: i32 = 2;
const ACL_REVISION: u32 = 2;

/// The runtime of Git Bash, whose presence next to `bash.exe` says it is that shell.
const MSYS_DLL: &str = "msys-2.0.dll";

/// Where tools keep what they would put in `%TEMP%` or a home folder. A command here
/// cannot write those, and `LocalLow` is the one folder of a profile Windows labels
/// low for this purpose, so nothing has to be relabelled and nothing lands in the
/// project. The npm cache is shared between projects by being here.
const SCRATCH_DIRS: [&str; 6] = ["tmp", "roaming", "local", "npm-cache", "go", "cargo"];

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn LocalFree(handle: *mut c_void) -> *mut c_void;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(
        token: *mut c_void,
        class: i32,
        info: *mut c_void,
        len: u32,
        needed: *mut u32,
    ) -> i32;
    fn SetTokenInformation(token: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
    fn CreateRestrictedToken(
        token: *mut c_void,
        flags: u32,
        disable_count: u32,
        disable: *const SidAndAttributes,
        delete_count: u32,
        delete: *const c_void,
        restrict_count: u32,
        restrict: *const SidAndAttributes,
        new_token: *mut *mut c_void,
    ) -> i32;
    fn ConvertStringSidToSidW(string_sid: *const u16, sid: *mut *mut c_void) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        descriptor: *const u16,
        revision: u32,
        security_descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn GetLengthSid(sid: *mut c_void) -> u32;
    fn EqualSid(a: *mut c_void, b: *mut c_void) -> i32;
    fn CreateProcessAsUserW(
        token: *mut c_void,
        application: *const u16,
        command_line: *mut u16,
        process_attributes: *const c_void,
        thread_attributes: *const c_void,
        inherit_handles: i32,
        flags: u32,
        environment: *const c_void,
        current_directory: *const u16,
        startup_info: *const StartupInfo,
        process_information: *mut ProcessInformation,
    ) -> i32;
    fn GetNamedSecurityInfoW(
        object: *const u16,
        object_type: i32,
        info: u32,
        owner: *mut *mut c_void,
        group: *mut *mut c_void,
        dacl: *mut *mut c_void,
        sacl: *mut *mut c_void,
        descriptor: *mut *mut c_void,
    ) -> u32;
    fn SetNamedSecurityInfoW(
        object: *const u16,
        object_type: i32,
        info: u32,
        owner: *mut c_void,
        group: *mut c_void,
        dacl: *mut c_void,
        sacl: *mut c_void,
    ) -> u32;
    fn SetFileSecurityW(path: *const u16, info: u32, descriptor: *mut c_void) -> i32;
    fn InitializeSecurityDescriptor(descriptor: *mut c_void, revision: u32) -> i32;
    fn SetSecurityDescriptorDacl(
        descriptor: *mut c_void,
        present: i32,
        acl: *mut c_void,
        defaulted: i32,
    ) -> i32;
    fn GetSecurityDescriptorControl(
        descriptor: *mut c_void,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
    fn SetSecurityDescriptorControl(descriptor: *mut c_void, of: u16, to: u16) -> i32;
    fn AddAccessAllowedAceEx(
        acl: *mut c_void,
        revision: u32,
        flags: u32,
        mask: u32,
        sid: *mut c_void,
    ) -> i32;
    fn GetAclInformation(acl: *mut c_void, info: *mut c_void, len: u32, class: i32) -> i32;
    fn GetAce(acl: *mut c_void, index: u32, ace: *mut *mut c_void) -> i32;
    fn DeleteAce(acl: *mut c_void, index: u32) -> i32;
    fn InitializeAcl(acl: *mut c_void, len: u32, revision: u32) -> i32;
    fn AddAccessDeniedAceEx(
        acl: *mut c_void,
        revision: u32,
        flags: u32,
        mask: u32,
        sid: *mut c_void,
    ) -> i32;
    fn AddAce(acl: *mut c_void, revision: u32, start: u32, ace: *mut c_void, len: u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: u32,
}

#[repr(C)]
#[derive(Default)]
struct AclSizeInformation {
    ace_count: u32,
    bytes_in_use: u32,
    bytes_free: u32,
}

#[repr(C)]
struct AceHeader {
    kind: u8,
    flags: u8,
    size: u16,
}

/// The header and the mask of an allow or deny ACE; the SID starts right after.
const ACE_SID_OFFSET: usize = 8;

/// A SID `ConvertStringSidToSidW` allocated, freed when dropped.
struct Sid(*mut c_void);

impl Sid {
    fn parse(text: &str) -> io::Result<Self> {
        let wide_text = wide(text);
        let mut raw = ptr::null_mut();
        // SAFETY: `wide_text` is NUL-terminated and outlives the call; the call
        // writes one pointer, which `Drop` frees with the documented `LocalFree`.
        if unsafe { ConvertStringSidToSidW(wide_text.as_ptr(), &mut raw) } == 0 {
            return Err(io::Error::other(format!("not a SID: {text}")));
        }
        Ok(Self(raw))
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: allocated by `ConvertStringSidToSidW`, freed exactly once.
        unsafe {
            LocalFree(self.0);
        }
    }
}

#[link(name = "user32")]
extern "system" {
    fn CreateDesktopW(
        desktop: *const u16,
        device: *const u16,
        mode: *const c_void,
        flags: u32,
        access: u32,
        attributes: *const DesktopAttributes,
    ) -> *mut c_void;
    fn CloseDesktop(desktop: *mut c_void) -> i32;
}

#[repr(C)]
struct DesktopAttributes {
    length: u32,
    descriptor: *mut c_void,
    inherit: i32,
}

const DESKTOP_ALL_ACCESS: u32 = 0x000F_01FF;

/// A desktop of the session's own, which is what keeps a command from the user's screen: a job
/// refuses the clipboard and window handles, but a capture of the screen is not one of those.
struct PrivateDesktop {
    handle: *mut c_void,
    // What a process is told to start on, as a nul-terminated wide string.
    name: Vec<u16>,
}

// SAFETY: the handle is opaque, this struct owns it, and it is only used to close it.
unsafe impl Send for PrivateDesktop {}
// SAFETY: as above: nothing reads through the handle.
unsafe impl Sync for PrivateDesktop {}

impl PrivateDesktop {
    /// The descriptor matters. A desktop takes its DACL and label from the token that creates
    /// it, and a low-integrity process that cannot use its desktop dies at startup with
    /// `STATUS_DLL_INIT_FAILED` (0xC0000142). So it names the user, whom the restricted token
    /// carries in both lists, and a low label.
    fn create(user_sid: &str) -> io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let name = format!(
            "seshat-sandboxd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let sddl = wide(&format!("D:P(A;;GA;;;{user_sid})S:(ML;;NW;;;LW)"));
        let mut descriptor = ptr::null_mut();
        // SAFETY: `sddl` is nul-terminated, and the call writes one pointer; the size is optional.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let attributes = DesktopAttributes {
            length: std::mem::size_of::<DesktopAttributes>() as u32,
            descriptor,
            inherit: 0,
        };
        let wide_name = wide(&name);
        // SAFETY: the name and attributes outlive the call; device and mode must be null.
        let handle = unsafe {
            CreateDesktopW(
                wide_name.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                DESKTOP_ALL_ACCESS,
                &attributes,
            )
        };
        let created = if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        // SAFETY: allocated by the conversion above and read by no one after the call.
        unsafe {
            LocalFree(descriptor);
        }
        created?;
        Ok(Self {
            handle,
            // No window station in the name: Windows then takes this process's, and a service or
            // a CI runner is not in `WinSta0`.
            name: wide_name,
        })
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        // SAFETY: the handle is this struct's, closed once. A failure cannot be reported from
        // a destructor, and the desktop goes away with the process anyway.
        unsafe {
            CloseDesktop(self.handle);
        }
    }
}

/// The restricted, low-integrity token a session's commands start with, and the one of a command let out.
pub struct ProjectIdentity {
    token: OwnedHandle,
    /// The same restrictions at the person's integrity: a command let out of the confinement of writes (1.4).
    unconfined: OwnedHandle,
    scratch: PathBuf,
    elevated: bool,
    desktop: PrivateDesktop,
}

impl ProjectIdentity {
    /// Builds the token and the scratch folders, or says why it could not.
    pub fn create(capability_sid: &str) -> io::Result<Self> {
        let token = restricted_low_token(capability_sid)?;
        let unconfined = restricted_token(capability_sid)?;
        let scratch = scratch_root()?;
        for dir in SCRATCH_DIRS {
            std::fs::create_dir_all(scratch.join(dir))?;
        }
        Ok(Self {
            token,
            unconfined,
            scratch,
            elevated: is_elevated()?,
            desktop: PrivateDesktop::create(&token_user_sid_string()?)?,
        })
    }

    /// Whether the app runs as an administrator, which Git Bash cannot start under.
    pub fn elevated(&self) -> bool {
        self.elevated
    }

    /// Lets the identity write in `dir`, what is already there included. A folder already marked is left as it is:
    /// marking walks everything it holds, seconds for each 50,000 files, which a command must not wait for. What was
    /// moved into it since gets the mark from `mark`, which the client runs apart (23.2).
    pub fn grant(&self, dir: &Path) -> io::Result<()> {
        if !too_wide(dir) && is_marked(dir) {
            return Ok(());
        }
        mark(dir).map(|_| ())
    }

    /// The shell to start for `program`, and the folders to put first on `PATH`; `path` is the command's own.
    ///
    /// Git Bash cannot start here from where it is installed. Its runtime creates a
    /// shared object named after the path of its DLL, and as soon as an ordinary Git
    /// Bash runs on the machine that object exists at medium integrity, where this
    /// token cannot open it: `NtCreateDirectoryObject ... 0xC0000022`. A copy has
    /// another path, so another object, and never meets a running Git Bash.
    ///
    /// Git starts the shell of its own install, for hooks, aliases, credential helpers and repositories on the disk,
    /// so the copy holds Git too (23.7), and is put first for any other shell where Git is on its `PATH`. Any other
    /// program comes back as it is.
    pub fn shell(&self, program: &str, path: &str) -> io::Result<(String, Option<String>)> {
        let Some(install) = msys_install(Path::new(program)) else {
            // A copy that cannot be made leaves Git as installed: the command still runs.
            let git = git_install(path)
                .and_then(|install| private_msys(&install, &self.scratch).ok())
                .map(|copy| copy.join("cmd").display().to_string());
            return Ok((program.to_string(), git));
        };
        // Under an elevated app its runtime stops at `NtSetInformationToken
        // (TokenDefaultDacl), 0xC0000022`, measured on CI. Naming the user in the token's
        // DACL and making it the owner did not change that. A clear refusal beats a shell
        // that dies at startup, and an agent should not run as an administrator anyway.
        if self.elevated {
            return Err(io::Error::other(
                "Git Bash cannot run in the project sandbox while the app runs as an administrator: start it normally",
            ));
        }
        let copy = private_msys(&install, &self.scratch)?;
        let bin = copy.join("usr").join("bin");
        let git = copy.join("mingw64").join("bin");
        let first = if git.is_dir() {
            format!("{};{}", git.display(), bin.display())
        } else {
            bin.display().to_string()
        };
        Ok((bin.join("bash.exe").display().to_string(), Some(first)))
    }

    /// Starts `command_line` under the token, with `env` plus the scratch folders; with
    /// `input`, its stdin is a pipe the client feeds.
    pub fn launch(
        &self,
        command_line: &str,
        env: &BTreeMap<String, String>,
        work_dir: &str,
        input: bool,
    ) -> io::Result<Process> {
        let env = with_git_settings(
            &with_build_folder(
                &with_cargo(&with_scratch(env, &self.scratch)),
                &self.scratch,
                Path::new(work_dir),
            ),
            &CONFINED_GIT,
        );
        let token = self.token.as_raw_handle();
        // Under an elevated app a command dies at startup with `STATUS_DLL_INIT_FAILED` when
        // told to have no console window, measured on a CI runner. An agent should not run as
        // an administrator, so a window there is the lesser problem.
        let flags = if self.elevated {
            LAUNCH_FLAGS & !CREATE_NO_WINDOW
        } else {
            LAUNCH_FLAGS
        };
        launch_in_job(
            command_line,
            &env,
            work_dir,
            input,
            None,
            Some(&self.desktop.name),
            "CreateProcessAsUserW",
            |parts| {
                // SAFETY: the token is owned by `self`; every pointer in `parts` is kept
                // alive by `launch_in_job` for the duration of this call.
                unsafe {
                    CreateProcessAsUserW(
                        token,
                        ptr::null(),
                        parts.line,
                        ptr::null(),
                        ptr::null(),
                        1,
                        flags,
                        parts.environment,
                        parts.directory,
                        parts.startup,
                        parts.created,
                    )
                }
            },
        )
    }
}

impl ProjectIdentity {
    /// Starts `command_line` let out of the confinement of writes, for what the person approved: at their integrity, on
    /// their desktop, with the environment as sent, Git's TLS aside, and the programs as installed. The token still names
    /// the refusals, so what is kept from commands is neither read nor changed by it and by what it starts. A command
    /// written to get around that can, by changing those rights (measured, `docs/spike-windows-outside-confinement.md`).
    pub fn launch_unconfined(
        &self,
        command_line: &str,
        env: &BTreeMap<String, String>,
        work_dir: &str,
        input: bool,
    ) -> io::Result<Process> {
        // The identity is as restricted for TLS here as inside; the person's credentials are this run's to use.
        let env = &with_git_settings(env, &CONFINED_GIT[..1]);
        let token = self.unconfined.as_raw_handle();
        let flags = if self.elevated {
            LAUNCH_FLAGS & !CREATE_NO_WINDOW
        } else {
            LAUNCH_FLAGS
        };
        launch_in_job(
            command_line,
            env,
            work_dir,
            input,
            None,
            None,
            "CreateProcessAsUserW",
            |parts| {
                // SAFETY: the token is owned by `self`; every pointer in `parts` is kept
                // alive by `launch_in_job` for the duration of this call.
                unsafe {
                    CreateProcessAsUserW(
                        token,
                        ptr::null(),
                        parts.line,
                        ptr::null(),
                        ptr::null(),
                        1,
                        flags,
                        parts.environment,
                        parts.directory,
                        parts.startup,
                        parts.created,
                    )
                }
            },
        )
    }
}

/// What Git is told by a command's environment, over its configuration files: its TLS from OpenSSL, since Windows'
/// own gives nothing to this identity ([measured](../docs/spike-windows-tools.md)), and, confined, no credential
/// helper, so that no credential reaches a command that did not have one before.
const CONFINED_GIT: [(&str, &str); 2] = [("http.sslBackend", "openssl"), ("credential.helper", "")];

/// `env` with Git given `settings` through `GIT_CONFIG_COUNT`, after those the client already gives.
fn with_git_settings(
    env: &BTreeMap<String, String>,
    settings: &[(&str, &str)],
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut given = 0;
    for (key, value) in env {
        if key.eq_ignore_ascii_case("GIT_CONFIG_COUNT") {
            given = value.parse().unwrap_or(0);
        } else {
            out.insert(key.clone(), value.clone());
        }
    }
    for (n, (key, value)) in settings.iter().enumerate() {
        out.insert(format!("GIT_CONFIG_KEY_{}", given + n), (*key).to_string());
        out.insert(
            format!("GIT_CONFIG_VALUE_{}", given + n),
            (*value).to_string(),
        );
    }
    out.insert(
        "GIT_CONFIG_COUNT".to_string(),
        (given + settings.len()).to_string(),
    );
    out
}

/// `env` with Cargo on the person's own folder, which commands read and cannot write, and offline: what is already
/// downloaded builds. Downloading cannot work here (Windows' TLS), so an empty folder of the sandbox's own would only
/// build projects with no dependency. Without such a folder the sandbox's stays.
fn with_cargo(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let of = |name: &str| {
        env.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    // `with_scratch` has replaced `CARGO_HOME`; the person's is the profile's.
    let Some(home) = of("USERPROFILE")
        .map(|profile| Path::new(profile).join(".cargo"))
        .filter(|home| home.is_dir())
    else {
        return env.clone();
    };
    let mut out: BTreeMap<String, String> = env
        .iter()
        .filter(|(key, _)| {
            !["CARGO_HOME", "CARGO_NET_OFFLINE"]
                .iter()
                .any(|name| key.eq_ignore_ascii_case(name))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    out.insert("CARGO_HOME".to_string(), home.display().to_string());
    out.insert("CARGO_NET_OFFLINE".to_string(), "true".to_string());
    out
}

/// `env` with Cargo building into a folder of the sandbox's own, one for each workspace, so that a project's `target`,
/// often its largest folder, is neither prepared nor written (23.10). What the client sent is replaced.
fn with_build_folder(
    env: &BTreeMap<String, String>,
    scratch: &Path,
    work_dir: &Path,
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = env
        .iter()
        .filter(|(key, _)| !key.eq_ignore_ascii_case("CARGO_TARGET_DIR"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let folder = scratch.join("cargo-target").join(workspace_key(work_dir));
    out.insert("CARGO_TARGET_DIR".to_string(), folder.display().to_string());
    out
}

/// A name for the Cargo workspace `work_dir` is in: the outermost folder above it, itself included, that holds a
/// `Cargo.lock`, else `work_dir`. Its own name, then what tells two of the same name apart.
fn workspace_key(work_dir: &Path) -> String {
    let workspace = work_dir
        .ancestors()
        .filter(|folder| folder.join("Cargo.lock").is_file())
        .last()
        .unwrap_or(work_dir);
    // Windows tells no case apart, nor one separator from the other.
    let path = workspace
        .display()
        .to_string()
        .replace('/', "\\")
        .to_lowercase();
    // FNV-1a: stable from one run of the program to the next, which the standard hasher does not promise.
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    let name: String = workspace
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    format!("{name}-{hash:016x}")
}

/// The client's environment, with what a confined command must not write to its real
/// location pointed into the scratch folders. These replace what the client sent: a
/// `TEMP` the command cannot write fails late and far from its cause. `HOME` stays,
/// so that git still reads the user's name and settings.
fn with_scratch(env: &BTreeMap<String, String>, scratch: &Path) -> BTreeMap<String, String> {
    let at = |name: &str| scratch.join(name).display().to_string();
    let replaced = [
        ("TEMP", at("tmp")),
        ("TMP", at("tmp")),
        ("APPDATA", at("roaming")),
        ("LOCALAPPDATA", at("local")),
        ("npm_config_cache", at("npm-cache")),
        // pip asks Windows for the profile's folders instead of reading `LOCALAPPDATA`, and Python then tries the names
        // of a temporary file there without end, since it may not write them: pip has to be told.
        ("PIP_CACHE_DIR", at("pip-cache")),
        ("GOPATH", at("go")),
        ("CARGO_HOME", at("cargo")),
        // .NET's first run writes in the profile, and so would a development certificate (24.14). Its downloaded
        // packages stay the person's, which commands read.
        ("DOTNET_CLI_HOME", at("dotnet")),
        ("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false".to_string()),
        // Poetry and virtualenv find the profile's folders as pip does, without reading `LOCALAPPDATA`.
        ("POETRY_CACHE_DIR", at("poetry-cache")),
        ("VIRTUALENV_OVERRIDE_APP_DATA", at("virtualenv")),
    ];
    let mut out: BTreeMap<String, String> = env
        .iter()
        .filter(|(key, _)| {
            !replaced
                .iter()
                .any(|(name, _)| key.eq_ignore_ascii_case(name))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (name, value) in replaced {
        out.insert(name.to_string(), value);
    }
    out
}

/// The install root of the Git Bash `program` belongs to: `<root>\bin\bash.exe` or
/// `<root>\usr\bin\bash.exe`, with the runtime in `<root>\usr\bin`.
fn msys_install(program: &Path) -> Option<PathBuf> {
    let name = program.file_name()?.to_str()?;
    if !name.eq_ignore_ascii_case("bash.exe") && !name.eq_ignore_ascii_case("bash") {
        return None;
    }
    program
        .ancestors()
        .skip(1)
        .take(3)
        .find(|root| root.join("usr").join("bin").join(MSYS_DLL).is_file())
        .map(Path::to_path_buf)
}

/// Whether `install` is Git for Windows, whose Git the copy holds too: an MSYS2 install has a `mingw64` of gigabytes.
fn holds_git(install: &Path) -> bool {
    install.join("cmd").join("git.exe").is_file()
        && install
            .join("mingw64")
            .join("bin")
            .join("git.exe")
            .is_file()
}

/// The Git for Windows found on `path`, by its `cmd\git.exe` or `mingw64\bin\git.exe`.
fn git_install(path: &str) -> Option<PathBuf> {
    std::env::split_paths(path).find_map(|folder| {
        if !folder.join("git.exe").is_file() {
            return None;
        }
        folder
            .ancestors()
            .skip(1)
            .take(2)
            .find(|root| holds_git(root) && root.join("usr").join("bin").join(MSYS_DLL).is_file())
            .map(Path::to_path_buf)
    })
}

/// The copy of `<install>\usr\bin`, `<install>\etc` and, for Git for Windows, its Git (`cmd` and `mingw64`) this
/// version uses, made once: about 250 MB. A new version gets a new copy and the
/// old one is removed. The copy goes to a temporary name and is renamed last, so a
/// session that finds the folder finds all of it.
fn private_msys(install: &Path, scratch: &Path) -> io::Result<PathBuf> {
    let dll = std::fs::metadata(install.join("usr").join("bin").join(MSYS_DLL))?;
    let modified = dll
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|age| age.as_secs())
        .unwrap_or(0);
    let git = holds_git(install);
    let git_length = if git {
        std::fs::metadata(install.join("mingw64").join("bin").join("git.exe"))?.len()
    } else {
        0
    };
    let name = format!("msys-{}-{modified}-{git_length}", dll.len());
    let target = scratch.join(&name);
    if target.is_dir() {
        return Ok(target);
    }

    // A name of this copy's own: another may be being made at once.
    static COPIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let building = scratch.join(format!(
        "{name}.{}-{}.tmp",
        std::process::id(),
        COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    copy_tree(
        &install.join("usr").join("bin"),
        &building.join("usr").join("bin"),
    )?;
    let etc = install.join("etc");
    if etc.is_dir() {
        copy_tree(&etc, &building.join("etc"))?;
    }
    if git {
        for folder in ["cmd", "mingw64"] {
            copy_tree(&install.join(folder), &building.join(folder))?;
        }
    }
    if let Err(err) = std::fs::rename(&building, &target) {
        let _ = std::fs::remove_dir_all(&building);
        // Another session made the same copy first.
        if !target.is_dir() {
            return Err(err);
        }
    }
    for entry in std::fs::read_dir(scratch)?.flatten() {
        let old = entry.file_name();
        let old = old.to_string_lossy();
        if old.starts_with("msys-") && old != name && !old.ends_with(".tmp") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    Ok(target)
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// `%LOCALAPPDATA%\..\LocalLow\Seshat\sandbox`. The sidecar reads this one variable of
/// its own, as the AppContainer launch does: a directory name, never a secret.
fn scratch_root() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::other("LOCALAPPDATA is not set"))?;
    let parent = Path::new(&local)
        .parent()
        .ok_or_else(|| io::Error::other("LOCALAPPDATA has no parent"))?;
    Ok(parent.join("LocalLow").join("Seshat").join("sandbox"))
}

/// [`restricted_token`], brought down to low integrity: what writes only where a folder is marked.
fn restricted_low_token(capability_sid: &str) -> io::Result<OwnedHandle> {
    let restricted = restricted_token(capability_sid)?;
    lower(&restricted)?;
    Ok(restricted)
}

/// The person's token without its privileges, restricted to identifiers among which `capability_sid` is: a folder
/// whose rights deny it is refused.
fn restricted_token(capability_sid: &str) -> io::Result<OwnedHandle> {
    let mut own = ptr::null_mut();
    // SAFETY: the pseudo-handle needs no closing; the call writes one handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call just produced this handle and nothing else owns it.
    let own = unsafe { OwnedHandle::from_raw_handle(own) };

    let capability = Sid::parse(capability_sid)?;
    let well_known = RESTRICTING_WELL_KNOWN
        .iter()
        .map(|sid| Sid::parse(sid))
        .collect::<io::Result<Vec<_>>>()?;
    let user = token_info(&own, TOKEN_USER)?;
    let logon = token_info(&own, TOKEN_LOGON_SID)?;
    // TOKEN_USER is one SID_AND_ATTRIBUTES. TOKEN_GROUPS is a count, aligned to a
    // pointer, then the array; the logon SID is its only entry.
    let user_sid = read_pointer(&user, 0);
    let logon_sid = read_pointer(&logon, std::mem::size_of::<usize>());

    let mut restricting: Vec<SidAndAttributes> = vec![capability.0, logon_sid, user_sid]
        .into_iter()
        .map(|sid| SidAndAttributes { sid, attributes: 0 })
        .collect();
    restricting.extend(well_known.iter().map(|sid| SidAndAttributes {
        sid: sid.0,
        attributes: 0,
    }));

    let mut restricted = ptr::null_mut();
    // SAFETY: `restricting` and the SIDs it points at live past this call, which
    // copies them into the new token.
    let ok = unsafe {
        CreateRestrictedToken(
            own.as_raw_handle(),
            DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
            0,
            ptr::null(),
            0,
            ptr::null(),
            restricting.len() as u32,
            restricting.as_ptr(),
            &mut restricted,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    Ok(unsafe { OwnedHandle::from_raw_handle(restricted) })
}

/// Brings `token` down to low integrity.
fn lower(token: &OwnedHandle) -> io::Result<()> {
    let low = Sid::parse(LOW_INTEGRITY_SID)?;
    let label = SidAndAttributes {
        sid: low.0,
        attributes: SE_GROUP_INTEGRITY,
    };
    // SAFETY: `low.0` is a valid SID; the length is the structure plus that SID, as
    // TOKEN_MANDATORY_LABEL is documented to be passed.
    let length = std::mem::size_of::<SidAndAttributes>() as u32 + unsafe { GetLengthSid(low.0) };
    // SAFETY: `label` and the SID live past the call, which copies them.
    let ok = unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TOKEN_INTEGRITY_LEVEL,
            &label as *const SidAndAttributes as *const c_void,
            length,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Whether this process runs elevated.
fn is_elevated() -> io::Result<bool> {
    let mut own = ptr::null_mut();
    // SAFETY: the pseudo-handle needs no closing; the call writes one handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut own) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call just produced this handle and nothing else owns it.
    let own = unsafe { OwnedHandle::from_raw_handle(own) };
    let mut elevated = 0u32;
    let mut needed = 0u32;
    // SAFETY: TOKEN_ELEVATION is one DWORD, and `elevated` is one.
    let ok = unsafe {
        GetTokenInformation(
            own.as_raw_handle(),
            TOKEN_ELEVATION,
            &mut elevated as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(elevated != 0)
}

fn token_info(token: &OwnedHandle, class: i32) -> io::Result<Vec<usize>> {
    let mut needed = 0u32;
    // SAFETY: a null buffer of length zero asks for the size, which is documented.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    // `usize` elements: the buffer holds pointers, so it must be aligned for them.
    let mut buffer = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
    // SAFETY: the buffer is at least `needed` bytes.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr() as *mut c_void,
            needed,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

fn read_pointer(buffer: &[usize], byte_offset: usize) -> *mut c_void {
    buffer[byte_offset / std::mem::size_of::<usize>()] as *mut c_void
}

/// The current user's SID as text, for the owner's own grant.
pub(crate) fn token_user_sid_string() -> io::Result<String> {
    let output = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .stdin(Stdio::null())
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim()
        .rsplit(',')
        .next()
        .map(|sid| sid.trim_matches('"').to_string())
        .filter(|sid| sid.starts_with("S-1-"))
        .ok_or_else(|| io::Error::other("could not read the user's SID"))
}

/// The kinds of file Windows starts as a program, at the lower of the person's level and the file's.
const PROGRAMS: [&str; 3] = ["exe", "com", "scr"];

/// The label of the person's own level, which refuses writing from below.
const MEDIUM_LABEL: &str = "S:(ML;;NW;;;ME)";

fn is_program(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| PROGRAMS.iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

/// The program files of `dir` and of the folders in it that carry no label of their own: what must be given the
/// person's level before `dir` is marked, or they would start restricted when the person starts them (23.11). Folders
/// marked already are left aside, a program there may be a command's, and links are not followed. What cannot be read
/// is left to marking, which says what is wrong with it.
fn unlabelled_programs(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if is_reparse(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                if !is_marked(&path) {
                    pending.push(path);
                }
            } else if is_program(&path) && !has_label(&path) {
                found.push(path);
            }
        }
    }
    found
}

/// Marks `dir` and everything it holds so that the identity may write there. The programs that were there keep the
/// person's level (23.11): they get it first, unless the folder carries the mark already.
///
/// Labelling needs `WRITE_OWNER`, which the owner of a folder on a data volume often only has through an inherited
/// Modify that does not include it. Then the owner gives itself full control first, which it may always do. That ACE
/// stays: it grants the user nothing they could not take, and walking a large project twice to remove it would cost
/// more than it is worth.
pub(crate) fn mark(dir: &Path) -> io::Result<bool> {
    if too_wide(dir) {
        return Err(io::Error::other(format!(
            "the project sandbox cannot work in {}: it holds a whole drive or the user's profile, so nothing would be confined. Open a project folder",
            dir.display()
        )));
    }
    let medium = SecurityDescriptor::parse(MEDIUM_LABEL)?;
    // Done before the mark, so that a preparation cut short loses nothing: no command writes here yet.
    let mut refused = if is_marked(dir) {
        Vec::new()
    } else {
        unlabelled_programs(dir)
    };
    refused.retain(|program| medium.apply(program).is_err());
    if icacls(dir, &["/setintegritylevel", "(OI)(CI)low", "/Q"]).is_ok() {
        return Ok(false);
    }
    let user = token_user_sid_string()?;
    // An entry the person had of their own is not the sandbox's to take back later.
    let had = has_entry(dir, &user)?;
    icacls(dir, &["/grant", &format!("*{user}:(OI)(CI)F"), "/Q"])
        .map_err(|detail| rights_refused(dir, &detail))?;
    for program in refused {
        // One that still refuses is left without a label, which is the person's level.
        let _ = medium.apply(&program);
    }
    icacls(dir, &["/setintegritylevel", "(OI)(CI)low", "/Q"])
        .map_err(|detail| rights_refused(dir, &detail))?;
    Ok(!had)
}

/// [`mark`] for `dir` and its own files alone: nothing is handed down to its folders, which are prepared each in turn,
/// or when a command needs them (23.10). What is made in `dir` afterwards inherits the mark as in any marked folder.
/// Its programs are not marked: those there before it get the person's level (23.11). Whether it added the account's
/// entry.
pub(crate) fn mark_alone(dir: &Path) -> io::Result<bool> {
    if too_wide(dir) {
        return Err(io::Error::other(format!(
            "the project sandbox cannot work in {}: it holds a whole drive or the user's profile, so nothing would be confined. Open a project folder",
            dir.display()
        )));
    }
    let folder = SecurityDescriptor::parse("S:(ML;OICI;NW;;;LW)")?;
    let file = SecurityDescriptor::parse("S:(ML;;NW;;;LW)")?;
    let medium = SecurityDescriptor::parse(MEDIUM_LABEL)?;
    // Read before the folder is marked: afterwards a program found without a label is left as it is.
    let fresh = !is_marked(dir);
    let mut added = false;
    if folder.apply(dir).is_err() {
        // As `mark`: where the account may not label, it first gives itself full control, here on this folder alone.
        let user = token_user_sid_string()?;
        let had = has_entry(dir, &user)?;
        allow_alone(dir, &user)?;
        folder
            .apply(dir)
            .map_err(|detail| rights_refused(dir, &detail))?;
        added = !had;
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        // A link is neither a file of this folder nor to be followed.
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let label = if !is_program(&path) {
            &file
        } else if fresh && !has_label(&path) {
            &medium
        } else {
            continue;
        };
        if label.apply(&path).is_err() && inherit_again(&path).is_ok_and(|taken| taken) {
            // One that still refuses stays as it was: a command is refused it, and told what to do.
            let _ = label.apply(&path);
        }
    }
    Ok(added)
}

/// Gives `account` full control of `dir` by an entry written on it alone, inherited by what is made in it.
fn allow_alone(dir: &Path, account: &str) -> io::Result<()> {
    let account = Sid::parse(account)?;
    let name = wide(&dir.display().to_string());
    let rights = Dacl::read(&name)?;
    let both = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
    let there = rights.find(ACCESS_ALLOWED_ACE_TYPE, &account, |flags, mask| {
        flags == both && mask == FILE_ALL_ACCESS
    })?;
    if there.is_some() {
        return Ok(());
    }
    let entries = rights.with_allow(&account, FILE_ALL_ACCESS, u32::from(both))?;
    write_alone(&name, entries.as_ptr() as *mut c_void, rights.protected()?)
}

/// Has Windows work out again what `file` inherits from its folder, its own entries kept; `false`, and nothing done,
/// for one whose inheritance is switched off.
fn inherit_again(file: &Path) -> io::Result<bool> {
    let mut name = wide(&file.display().to_string());
    let rights = Dacl::read(&name)?;
    if rights.protected()? {
        return Ok(false);
    }
    // SAFETY: `name` is NUL-terminated and the ACL is the one just read, alive in `rights`; the owner, group and SACL
    // are not being set.
    let code = unsafe {
        SetNamedSecurityInfoW(
            name.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            rights.acl,
            ptr::null_mut(),
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(true)
}

/// Whether `dir` has an entry of its own, not inherited, allowing `account` something.
fn has_entry(dir: &Path, account: &str) -> io::Result<bool> {
    let account = Sid::parse(account)?;
    let rights = Dacl::read(&wide(&dir.display().to_string()))?;
    Ok(rights
        .find(ACCESS_ALLOWED_ACE_TYPE, &account, |flags, _| {
            flags & INHERITED_ACE == 0
        })?
        .is_some())
}

/// Takes off `dir` the entry `mark` added: the account's own full control, inherited by what the folder holds. Any
/// other entry of the account stays.
pub(crate) fn remove_entry(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let account = Sid::parse(&token_user_sid_string()?)?;
    let mut name = wide(&dir.display().to_string());
    let rights = Dacl::read(&name)?;
    let both = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
    let Some(index) = rights.find(ACCESS_ALLOWED_ACE_TYPE, &account, |flags, mask| {
        flags == both && mask == FILE_ALL_ACCESS
    })?
    else {
        return Ok(());
    };
    // SAFETY: the index was just found in this ACL.
    if unsafe { DeleteAce(rights.acl, index) } == 0 {
        return Err(io::Error::last_os_error());
    }
    write_dacl(&mut name, rights.acl)
}

/// Every right that changes an object: writing it, adding to it, removing it or what it holds, and its attributes.
const WRITES: u32 = 0x2 | 0x4 | 0x10 | FILE_DELETE_CHILD | 0x100 | DELETE;
/// Every right that changes an object, or who may.
const CHANGE: u32 = WRITES | WRITE_DAC_RIGHT | WRITE_OWNER_RIGHT;
/// What is refused on a path kept from commands: reading what it holds, and changing it (23.8l). Not who may change it:
/// its owner always may.
const REFUSED: u32 = FILE_READ_DATA | WRITES;
/// On the folder a command writes, above a guarded file: removing what is in it by its own right, and changing its
/// rights.
const HOLD_ROOT: u32 = FILE_DELETE_CHILD | WRITE_DAC_RIGHT | WRITE_OWNER_RIGHT;
/// On a folder between the two: removing or renaming it too.
const HOLD: u32 = HOLD_ROOT | DELETE;
const DELETE: u32 = 0x1_0000;
const WRITE_DAC_RIGHT: u32 = 0x4_0000;
const WRITE_OWNER_RIGHT: u32 = 0x8_0000;
const READ_CONTROL: u32 = 0x2_0000;
const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
/// *Owner rights*: an entry for it replaces what owning an object gives by itself, the change of its rights included, so
/// that a refusal before it holds against the owner's commands.
const OWNER_RIGHTS: &str = "S-1-3-4";
/// What the guard's owner entry leaves the owner: what owning gives, reading the rights and changing them. A command is
/// refused that by the entry that comes first; the person must keep it, or on a folder where their right to change
/// rights comes from marking's entry alone, nothing takes the guard back once that entry is gone (23.8m).
const OWNER_KEEPS: u32 = READ_CONTROL | WRITE_DAC_RIGHT;

/// What to guard in `folder`: each guarded path that is there and each folder above it up to `folder`, with the rights
/// to refuse on it and whether what it holds inherits that.
fn guarded(folder: &Path) -> Vec<(PathBuf, u32, bool)> {
    let mut found: Vec<(PathBuf, u32, bool)> = Vec::new();
    for name in crate::guard::places(folder) {
        let path = folder.join(name);
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_reparse(&metadata) {
            continue;
        }
        let mut above = path.parent();
        while let Some(parent) = above.filter(|parent| parent.starts_with(folder)) {
            let mask = if parent == folder { HOLD_ROOT } else { HOLD };
            if !found.iter().any(|(other, ..)| other == parent) {
                found.push((parent.to_path_buf(), mask, false));
            }
            above = parent.parent();
        }
        found.push((path, CHANGE, metadata.is_dir()));
    }
    found
}

/// Refuses the commands carrying `capability_sid` any change of the files of `folder` that run later. Applied before
/// each command: a file the person's own programs replace, as `git config` does, comes without it. Costs a few reads of
/// rights when all is guarded already.
pub(crate) fn guard(capability_sid: &str, folder: &Path) -> io::Result<()> {
    let sid = Sid::parse(capability_sid)?;
    let owner = Sid::parse(OWNER_RIGHTS)?;
    for (path, mask, inherited) in guarded(folder) {
        let mut name = wide(&path.display().to_string());
        let rights = Dacl::read(&name)?;
        let refused = rights.find(ACCESS_DENIED_ACE_TYPE, &sid, |_, found| {
            found & mask == mask
        })?;
        let left = rights.find(ACCESS_ALLOWED_ACE_TYPE, &owner, |flags, found| {
            flags & INHERITED_ACE == 0 && found == OWNER_KEEPS
        })?;
        // A guard of an earlier version, whose owner entry left less, is written again.
        if refused.is_some() && left.is_some() {
            continue;
        }
        let flags = if inherited {
            u32::from(OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE)
        } else {
            0
        };
        // Alone, an object is written without Windows walking what it holds to carry its entries down.
        let protected = rights.protected()?;
        let entries = rights.with_guard(&sid, &owner, mask, flags, !inherited)?;
        write_guard(
            &mut name,
            entries.as_ptr() as *mut c_void,
            inherited,
            protected,
        )?;
    }
    Ok(())
}

/// Writes the rights of a guarded object: carried down to what it holds where `inherited`, else on it alone, without
/// Windows walking what it holds.
fn write_guard(
    name: &mut [u16],
    acl: *mut c_void,
    inherited: bool,
    protected: bool,
) -> io::Result<()> {
    if inherited {
        write_dacl(name, acl)
    } else {
        write_alone(name, acl, protected)
    }
}

/// Where a guard of `folder` may have been written, whether or not what was there still is, with whether what each holds
/// inherits it: the hooks folder's entries alone were carried down.
fn guard_places(folder: &Path) -> Vec<(PathBuf, bool)> {
    let places = [".git", ".seshat"]
        .into_iter()
        .chain(crate::guard::GUARDED)
        .map(|name| folder.join(name));
    std::iter::once(folder.to_path_buf())
        .chain(places)
        .filter_map(|path| {
            let metadata = std::fs::symlink_metadata(&path).ok()?;
            let inherited = metadata.is_dir() && path.ends_with(".git/hooks");
            (!is_reparse(&metadata)).then_some((path, inherited))
        })
        .collect()
}

/// Completes the guard an earlier version wrote in `folder`: its owner entry left the owner reading the rights alone.
/// Called before the account's entry is taken off, while that entry still allows the change (23.8m).
pub(crate) fn complete_guard(folder: &Path) -> io::Result<()> {
    let owner = Sid::parse(OWNER_RIGHTS)?;
    for (path, inherited) in guard_places(folder) {
        let mut name = wide(&path.display().to_string());
        let rights = Dacl::read(&name)?;
        // An owner's entry alone may be the person's own: the guard's stands beside a refusal of the guard's.
        if !rights.refuses_as_a_guard()? {
            continue;
        }
        let Some(index) = rights.find(ACCESS_ALLOWED_ACE_TYPE, &owner, |flags, mask| {
            flags & INHERITED_ACE == 0 && mask == READ_CONTROL
        })?
        else {
            continue;
        };
        rights.set_mask(index, OWNER_KEEPS)?;
        write_guard(&mut name, rights.acl, inherited, rights.protected()?)?;
    }
    Ok(())
}

/// Takes back what `guard` wrote in `folder`.
pub fn unguard(capability_sid: &str, folder: &Path) -> io::Result<()> {
    let sid = Sid::parse(capability_sid)?;
    let owner = Sid::parse(OWNER_RIGHTS)?;
    // The folders above are looked at whether or not what they held is still there.
    for (path, inherited) in guard_places(folder) {
        let mut name = wide(&path.display().to_string());
        let rights = Dacl::read(&name)?;
        let mut changed = false;
        while let Some(index) = rights.find(ACCESS_DENIED_ACE_TYPE, &sid, |flags, _| {
            flags & INHERITED_ACE == 0
        })? {
            // SAFETY: the index was just found in this ACL.
            if unsafe { DeleteAce(rights.acl, index) } == 0 {
                return Err(io::Error::last_os_error());
            }
            changed = true;
        }
        // The owner's entry is the guard's only where the guard was.
        if changed {
            while let Some(index) =
                rights.find(ACCESS_ALLOWED_ACE_TYPE, &owner, |flags, mask| {
                    flags & INHERITED_ACE == 0 && (mask == OWNER_KEEPS || mask == READ_CONTROL)
                })?
            {
                // SAFETY: as above.
                if unsafe { DeleteAce(rights.acl, index) } == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            write_guard(&mut name, rights.acl, inherited, rights.protected()?)?;
        }
    }
    Ok(())
}

/// Writes the rights of one object, leaving what it holds as it is; `protected` when it takes nothing from above, which
/// it then goes on not doing.
fn write_alone(name: &[u16], acl: *mut c_void, protected: bool) -> io::Result<()> {
    let kept = if protected { SE_DACL_PROTECTED } else { 0 };
    // A security descriptor is 40 bytes here; `u64`s give it the alignment Windows asks of it.
    let mut absolute = [0u64; 8];
    let pointer = absolute.as_mut_ptr() as *mut c_void;
    // SAFETY: `absolute` and `acl` live past every call, and `name` is NUL-terminated.
    if unsafe { InitializeSecurityDescriptor(pointer, 1) } == 0
        || unsafe { SetSecurityDescriptorDacl(pointer, 1, acl, 0) } == 0
        // Kept as one that inherits from above, so that a later change there still reaches it.
        || unsafe {
            SetSecurityDescriptorControl(
                pointer,
                SE_DACL_AUTO_INHERIT | SE_DACL_PROTECTED,
                SE_DACL_AUTO_INHERIT | kept,
            )
        } == 0
        || unsafe { SetFileSecurityW(name.as_ptr(), DACL_SECURITY_INFORMATION, pointer) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `SE_DACL_AUTO_INHERIT_REQ` and `SE_DACL_AUTO_INHERITED`.
const SE_DACL_AUTO_INHERIT: u16 = 0x0100 | 0x0400;
/// The rights take nothing from the folder above.
const SE_DACL_PROTECTED: u16 = 0x1000;

/// Takes the mark off `dir` and off everything it holds, what commands made there included, so that no command writes
/// there any more. Links are not followed. A folder of `kept` inside it keeps its mark, now as its own. Each object is
/// changed on its own: asking Windows to carry a change down would walk the tree again at every folder.
pub(crate) fn release(dir: &Path, kept: &[PathBuf]) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    if too_wide(dir) {
        return Err(io::Error::other(
            "a whole drive or the user's profile is never marked, nor unmarked",
        ));
    }
    // Real paths: long names are reached, and a kept folder is known however it was named.
    let root = dir.canonicalize()?;
    let kept: Vec<PathBuf> = kept
        .iter()
        .filter_map(|folder| folder.canonicalize().ok())
        .filter(|folder| folder.starts_with(&root))
        .collect();
    if kept.contains(&root) {
        return Ok(());
    }
    let none = SecurityDescriptor::parse("S:")?;
    let own = SecurityDescriptor::parse("S:(ML;OICI;NW;;;LW)")?;
    let mut failed = None;
    let mut pending = vec![root];
    while let Some(path) = pending.pop() {
        if kept.contains(&path) {
            if is_marked(&path) {
                own.apply(&path)?;
            }
            continue;
        }
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                failed.get_or_insert(error);
                continue;
            }
        };
        if is_reparse(&metadata) {
            continue;
        }
        if has_label(&path) {
            if let Err(error) = none.apply(&path) {
                if error.kind() != io::ErrorKind::NotFound {
                    failed.get_or_insert(io::Error::new(
                        error.kind(),
                        format!("{} keeps its mark: {error}", path.display()),
                    ));
                }
            }
        }
        if metadata.is_dir() {
            match std::fs::read_dir(&path) {
                Ok(entries) => pending.extend(entries.flatten().map(|entry| entry.path())),
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

/// A security descriptor written as text, freed when dropped.
struct SecurityDescriptor(*mut c_void);

impl SecurityDescriptor {
    fn parse(text: &str) -> io::Result<Self> {
        let wide_text = wide(text);
        let mut raw = ptr::null_mut();
        // SAFETY: `wide_text` is NUL-terminated; the call writes one pointer, which `Drop` frees with the documented
        // `LocalFree`.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide_text.as_ptr(),
                1,
                &mut raw,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(raw))
    }

    /// Writes its label on `path` alone.
    fn apply(&self, path: &Path) -> io::Result<()> {
        let path = wide(&path.display().to_string());
        // SAFETY: `path` is NUL-terminated and the descriptor lives as long as `self`.
        if unsafe { SetFileSecurityW(path.as_ptr(), LABEL_SECURITY_INFORMATION, self.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the conversion, freed exactly once.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Whether `path` carries any integrity label. One that cannot be read is taken as carrying one, so that taking it off
/// is tried and its failure said.
fn has_label(path: &Path) -> bool {
    read_label(path).is_none_or(|label| {
        !label.acl.is_null() && label.size().is_ok_and(|info| info.ace_count > 0)
    })
}

/// The label of `path`, in the descriptor that holds it.
fn read_label(path: &Path) -> Option<Dacl> {
    let path = wide(&path.display().to_string());
    let (mut sacl, mut descriptor) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: `path` is NUL-terminated; the call writes two pointers, and the descriptor they point into is freed
    // by `Dacl`.
    let code = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut sacl,
            &mut descriptor,
        )
    };
    (code == 0).then(|| Dacl {
        descriptor,
        acl: sacl,
    })
}

/// Whether `dir` carries the mark: a low label that what it holds, and what is made in it, inherits. Reading it costs
/// the same however much the folder holds. A folder whose label cannot be read is taken as unmarked.
pub(crate) fn is_marked(dir: &Path) -> bool {
    let Ok(low) = Sid::parse(LOW_INTEGRITY_SID) else {
        return false;
    };
    let Some(label) = read_label(dir) else {
        return false;
    };
    if label.acl.is_null() {
        return false;
    }
    let Ok(info) = label.size() else {
        return false;
    };
    (0..info.ace_count).any(|index| {
        let mut ace = ptr::null_mut();
        // SAFETY: the index is below the count, and the call writes one pointer into the ACL, which `label` keeps
        // alive.
        if unsafe { GetAce(label.acl, index, &mut ace) } == 0 {
            return false;
        }
        // SAFETY: every ACE starts with this header.
        let header = unsafe { &*(ace as *const AceHeader) };
        let inherited_by_all = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
        header.kind == SYSTEM_MANDATORY_LABEL_ACE_TYPE
            && header.flags & inherited_by_all == inherited_by_all
            // SAFETY: a label ACE holds its SID where a deny ACE does, and both SIDs are valid.
            && unsafe { EqualSid((ace as *mut u8).add(ACE_SID_OFFSET) as *mut c_void, low.0) } != 0
    })
}

/// What the person is told when Windows will not let the folder's rights change: in practice the folder is another
/// account's (a program running under its own made it), which only an administrator can undo. What to do comes first,
/// since a long line is cut where it is shown.
fn rights_refused(dir: &Path, detail: &io::Error) -> io::Error {
    let dir = dir.display();
    io::Error::new(
        detail.kind(),
        format!(
            "the project sandbox cannot work in {dir}: your account may not change this folder's rights, which \
             usually means another account or program owns it. Use Repair on the project in Studio, take ownership of it \
             from an administrator terminal (takeown /f \"{dir}\"), or turn the sandbox off in Settings. \
             Detail: {detail}"
        ),
    )
}

fn icacls(dir: &Path, args: &[&str]) -> io::Result<()> {
    let output = Command::new("icacls")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::other(format!(
        "icacls {} on {}: {} {}",
        args.join(" "),
        dir.display(),
        detail.trim(),
        errors.trim()
    )))
}

/// A DACL read from a path, with the descriptor that holds it.
struct Dacl {
    descriptor: *mut c_void,
    acl: *mut c_void,
}

impl Dacl {
    fn read(path: &[u16]) -> io::Result<Self> {
        let (mut acl, mut descriptor) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: `path` is NUL-terminated; the call writes two pointers, and the
        // descriptor they point into is freed by `Drop`.
        let code = unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut acl,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        Ok(Self { descriptor, acl })
    }

    /// Whether these rights take nothing from the folder above.
    fn protected(&self) -> io::Result<bool> {
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: the descriptor is the one read, alive here; the call writes the two numbers.
        let ok =
            unsafe { GetSecurityDescriptorControl(self.descriptor, &mut control, &mut revision) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(control & SE_DACL_PROTECTED != 0)
    }

    /// These rights with `mask` refused to `deny` first, the entry carrying `flags`, then each entry `keep` takes, told
    /// whether it was inherited and whether it is a refusal to `deny`.
    fn with_deny(
        &self,
        deny: &Sid,
        mask: u32,
        flags: u32,
        keep: impl Fn(bool, bool) -> bool,
    ) -> io::Result<Vec<u64>> {
        let info = self.size()?;
        // SAFETY: `deny.0` is a valid SID.
        let ace_size = ACE_SID_OFFSET as u32 + unsafe { GetLengthSid(deny.0) };
        // `u64` elements, so the new ACL has the alignment the API asks of it.
        let mut buffer = vec![0u64; (info.bytes_in_use + ace_size + 16).div_ceil(8) as usize];
        let acl = buffer.as_mut_ptr() as *mut c_void;
        let size = (buffer.len() * 8) as u32;
        // Deny ACEs come first in canonical order: this one goes in front of the rest.
        // SAFETY: the buffer is `size` bytes, lives past every call below, and has room for this ACE.
        if unsafe { InitializeAcl(acl, size, ACL_REVISION) } == 0
            || unsafe { AddAccessDeniedAceEx(acl, ACL_REVISION, flags, mask, deny.0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        for index in 0..info.ace_count {
            let mut ace = ptr::null_mut();
            // SAFETY: the index is below the count; the pointer is into `self`, alive here.
            if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every ACE starts with this header.
            let header = unsafe { &*(ace as *const AceHeader) };
            let ours = header.kind == ACCESS_DENIED_ACE_TYPE
                // SAFETY: a deny ACE holds its SID at this offset, and both SIDs are valid.
                && unsafe { EqualSid((ace as *mut u8).add(ACE_SID_OFFSET) as *mut c_void, deny.0) } != 0;
            if !keep(header.flags & INHERITED_ACE != 0, ours) {
                continue;
            }
            // SAFETY: `ace` is `header.size` bytes, and the buffer has room for the old ACL.
            if unsafe { AddAce(acl, ACL_REVISION, u32::MAX, ace, u32::from(header.size)) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(buffer)
    }

    /// These rights with `mask` allowed to `account` by an entry carrying `flags`, after the entries written here and
    /// before the inherited ones, as Windows orders them.
    fn with_allow(&self, account: &Sid, mask: u32, flags: u32) -> io::Result<Vec<u64>> {
        let info = self.size()?;
        // SAFETY: `account.0` is a valid SID.
        let ace_size = ACE_SID_OFFSET as u32 + unsafe { GetLengthSid(account.0) };
        // `u64` elements, so the new ACL has the alignment the API asks of it.
        let mut buffer = vec![0u64; (info.bytes_in_use + ace_size + 16).div_ceil(8) as usize];
        let acl = buffer.as_mut_ptr() as *mut c_void;
        let size = (buffer.len() * 8) as u32;
        // SAFETY: the buffer is `size` bytes and lives past every call below.
        if unsafe { InitializeAcl(acl, size, ACL_REVISION) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut added = false;
        // SAFETY: the buffer has room for this ACE, and `account.0` is a valid SID.
        let add = || unsafe { AddAccessAllowedAceEx(acl, ACL_REVISION, flags, mask, account.0) };
        for index in 0..info.ace_count {
            let mut ace = ptr::null_mut();
            // SAFETY: the index is below the count; the pointer is into `self`, alive here.
            if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every ACE starts with this header.
            let header = unsafe { &*(ace as *const AceHeader) };
            if !added && header.flags & INHERITED_ACE != 0 {
                if add() == 0 {
                    return Err(io::Error::last_os_error());
                }
                added = true;
            }
            // SAFETY: `ace` is `header.size` bytes, and the buffer has room for the old ACL.
            if unsafe { AddAce(acl, ACL_REVISION, u32::MAX, ace, u32::from(header.size)) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        if !added && add() == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(buffer)
    }

    /// The rights the explicit refusals to `sid` name, all together.
    fn refused_to(&self, sid: &Sid) -> io::Result<u32> {
        let found = std::cell::Cell::new(0);
        self.find(ACCESS_DENIED_ACE_TYPE, sid, |flags, mask| {
            if flags & INHERITED_ACE == 0 {
                found.set(found.get() | mask);
            }
            false
        })?;
        Ok(found.get())
    }

    fn size(&self) -> io::Result<AclSizeInformation> {
        let mut info = AclSizeInformation::default();
        // SAFETY: `info` has the layout the class documents, and the ACL is valid.
        let ok = unsafe {
            GetAclInformation(
                self.acl,
                &mut info as *mut _ as *mut c_void,
                std::mem::size_of::<AclSizeInformation>() as u32,
                ACL_SIZE_INFORMATION,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    /// The index of the first entry of `kind` that names `sid` and that `wanted` takes, given its flags and the rights
    /// it names.
    fn find(
        &self,
        kind: u8,
        sid: &Sid,
        wanted: impl Fn(u8, u32) -> bool,
    ) -> io::Result<Option<u32>> {
        if self.acl.is_null() {
            return Ok(None);
        }
        for index in 0..self.size()?.ace_count {
            let mut ace = ptr::null_mut();
            // SAFETY: the index is below the count, and the call writes one pointer into the ACL, which `self` keeps
            // alive.
            if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every ACE starts with this header.
            let header = unsafe { &*(ace as *const AceHeader) };
            if header.kind != kind {
                continue;
            }
            // SAFETY: an allow or deny ACE holds its mask right after the header, and its SID at the offset; both SIDs
            // are valid.
            let (mask, same) = unsafe {
                let mask = *((ace as *const u8).add(4) as *const u32);
                let held = (ace as *mut u8).add(ACE_SID_OFFSET) as *mut c_void;
                (mask, EqualSid(held, sid.0) != 0)
            };
            if same && wanted(header.flags, mask) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    /// Whether one of these rights' own entries refuses exactly what a guard refuses, on one of its places.
    fn refuses_as_a_guard(&self) -> io::Result<bool> {
        if self.acl.is_null() {
            return Ok(false);
        }
        for index in 0..self.size()?.ace_count {
            let mut ace = ptr::null_mut();
            // SAFETY: the index is below the count, and the call writes one pointer into the ACL, which `self` keeps
            // alive.
            if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every ACE starts with this header.
            let header = unsafe { &*(ace as *const AceHeader) };
            if header.kind != ACCESS_DENIED_ACE_TYPE || header.flags & INHERITED_ACE != 0 {
                continue;
            }
            // SAFETY: a deny ACE holds its mask right after the header.
            let mask = unsafe { *((ace as *const u8).add(4) as *const u32) };
            if [HOLD_ROOT, HOLD, CHANGE].contains(&mask) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Changes the rights the entry at `index` names, in this copy of them.
    fn set_mask(&self, index: u32, mask: u32) -> io::Result<()> {
        let mut ace = ptr::null_mut();
        // SAFETY: the call writes one pointer into the ACL, which `self` keeps alive; an index out of it fails.
        if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: an allow or deny ACE holds its mask right after the header, within the ACE, and nothing else reads
        // this copy meanwhile.
        unsafe { *((ace as *mut u8).add(4) as *mut u32) = mask };
        Ok(())
    }

    /// These rights with a guard: `mask` refused to `deny` first, the rights' own entries next, then the owner's entry
    /// that leaves it what owning gives, after the refusal, and with `inherited` what came from above. Both entries
    /// carry `flags`.
    fn with_guard(
        &self,
        deny: &Sid,
        owner: &Sid,
        mask: u32,
        flags: u32,
        inherited: bool,
    ) -> io::Result<Vec<u64>> {
        let info = self.size()?;
        // SAFETY: both SIDs are valid.
        let added = unsafe { GetLengthSid(deny.0) + GetLengthSid(owner.0) };
        let bytes = info.bytes_in_use + added + 2 * ACE_SID_OFFSET as u32 + 32;
        let mut buffer = vec![0u64; bytes.div_ceil(8) as usize];
        let acl = buffer.as_mut_ptr() as *mut c_void;
        let size = (buffer.len() * 8) as u32;
        // SAFETY: the buffer is `size` bytes and lives past every call below; the SIDs are valid.
        if unsafe { InitializeAcl(acl, size, ACL_REVISION) } == 0
            || unsafe { AddAccessDeniedAceEx(acl, ACL_REVISION, flags, mask, deny.0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let copy = |wanted_inherited: bool| -> io::Result<()> {
            for index in 0..info.ace_count {
                let mut ace = ptr::null_mut();
                // SAFETY: the index is below the count.
                if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: every ACE starts with this header.
                let header = unsafe { &*(ace as *const AceHeader) };
                if (header.flags & INHERITED_ACE != 0) != wanted_inherited {
                    continue;
                }
                // SAFETY: an allow or deny ACE holds its SID at the offset; the others are only copied.
                let named = |sid: &Sid| unsafe {
                    EqualSid((ace as *mut u8).add(ACE_SID_OFFSET) as *mut c_void, sid.0) != 0
                };
                // The guard's own entries, when written before for fewer rights, are not written twice.
                let ours = !wanted_inherited
                    && ((header.kind == ACCESS_DENIED_ACE_TYPE && named(deny))
                        || (header.kind == ACCESS_ALLOWED_ACE_TYPE && named(owner)));
                if ours {
                    continue;
                }
                // SAFETY: the ACE is `size` bytes of the ACL read; the new ACL has room for all of them.
                if unsafe { AddAce(acl, ACL_REVISION, u32::MAX, ace, u32::from(header.size)) } == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        };
        copy(false)?;
        // SAFETY: as above.
        if unsafe { AddAccessAllowedAceEx(acl, ACL_REVISION, flags, OWNER_KEEPS, owner.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if inherited {
            copy(true)?;
        }
        Ok(buffer)
    }

    /// The index of the explicit deny ACE that names `sid`, if there is one.
    fn find_deny(&self, sid: &Sid) -> io::Result<Option<u32>> {
        for index in 0..self.size()?.ace_count {
            let mut ace = ptr::null_mut();
            // SAFETY: the index is below the count, and the call writes one pointer
            // into the ACL, which `self` keeps alive.
            if unsafe { GetAce(self.acl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every ACE starts with this header.
            let header = unsafe { &*(ace as *const AceHeader) };
            if header.kind != ACCESS_DENIED_ACE_TYPE || header.flags & INHERITED_ACE != 0 {
                continue;
            }
            // SAFETY: a deny ACE holds its SID at this offset, and both SIDs are valid.
            let same =
                unsafe { EqualSid((ace as *mut u8).add(ACE_SID_OFFSET) as *mut c_void, sid.0) };
            if same != 0 {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}

impl Drop for Dacl {
    fn drop(&mut self) {
        // SAFETY: allocated by `GetNamedSecurityInfoW`, freed exactly once.
        unsafe {
            LocalFree(self.descriptor);
        }
    }
}

fn write_dacl(path: &mut [u16], acl: *mut c_void) -> io::Result<()> {
    // SAFETY: `path` is NUL-terminated and `acl` is valid; the owner, group and SACL
    // are not being set. The system propagates the change to what inherits from it.
    let code = unsafe {
        SetNamedSecurityInfoW(
            path.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null_mut(),
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(())
}

/// Whether granting `dir` would hand a command a whole drive or the user's profile. A
/// path that cannot be resolved is left to the grant, which then fails on it.
pub(crate) fn too_wide(dir: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    if dir.parent().is_none() {
        return true;
    }
    let Some(home) = std::env::var_os("USERPROFILE") else {
        return false;
    };
    let Ok(home) = Path::new(&home).canonicalize() else {
        return false;
    };
    let lower = |path: &Path| path.display().to_string().to_lowercase();
    Path::new(&lower(&home)).starts_with(lower(&dir))
}

/// Keeps `path` from a command carrying `capability_sid`: it neither reads nor changes it, nor removes it through the
/// folder above (23.8l). A path that does not exist is skipped: the list names what may be on a machine. Doing it twice
/// changes nothing.
pub fn protect(capability_sid: &str, path: &Path) -> io::Result<()> {
    restore(capability_sid, path).map(|_| ())
}

/// As [`protect`], and whether anything had to be written: the refusal was not there, or not all of it. A path that is
/// not there has nothing to refuse.
pub fn restore(capability_sid: &str, path: &Path) -> io::Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let sid = Sid::parse(capability_sid)?;
    let mut written = false;
    for target in protection_targets(path) {
        written |= protect_object(&sid, &target)?;
        written |= hold_above(&sid, &target)?;
    }
    Ok(written)
}

/// What a named path stands for: itself and, if it is a link, what it leads to. A refusal on a
/// junction alone leaves its target readable by its real name, measured.
fn protection_targets(path: &Path) -> Vec<PathBuf> {
    let mut targets = vec![path.to_path_buf()];
    if let Ok(real) = path.canonicalize() {
        // Both sides resolved, so a path that is no link is not named twice.
        if path.is_symlink() || std::fs::symlink_metadata(path).is_ok_and(|m| is_reparse(&m)) {
            targets.push(real);
        }
    }
    targets
}

fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Writes the refusal on `path` itself, inherited by what a folder holds, unless it is all there; whether it wrote.
fn protect_object(sid: &Sid, path: &Path) -> io::Result<bool> {
    let mut name = wide(&path.display().to_string());
    let old = Dacl::read(&name)?;
    let flags = if path.is_dir() {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        0
    };
    let held = old.find(ACCESS_DENIED_ACE_TYPE, sid, |found, mask| {
        found & INHERITED_ACE == 0 && found & flags == flags && mask & REFUSED == REFUSED
    })?;
    if held.is_some() {
        return Ok(false);
    }
    // One entry holds all that was refused here before, an earlier version's reads included. The inherited ones are
    // rebuilt from the folder above by the system when the rights are set.
    let mask = REFUSED | old.refused_to(sid)?;
    let entries = old.with_deny(sid, mask, u32::from(flags), |inherited, ours| {
        !inherited && !ours
    })?;
    write_dacl(&mut name, entries.as_ptr() as *mut c_void)?;
    Ok(true)
}

/// Refuses the commands carrying `sid` the removal of what the folder above `path` holds, by that folder's right: on
/// the folder alone. Whether it wrote. Nothing where the person may not change that folder's rights, as at a drive's
/// root.
fn hold_above(sid: &Sid, path: &Path) -> io::Result<bool> {
    let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        return Ok(false);
    };
    let name = wide(&parent.display().to_string());
    let write = || -> io::Result<bool> {
        let rights = Dacl::read(&name)?;
        let held = rights.find(ACCESS_DENIED_ACE_TYPE, sid, |_, mask| {
            mask & FILE_DELETE_CHILD != 0
        })?;
        if held.is_some() {
            return Ok(false);
        }
        let entries = rights.with_deny(sid, FILE_DELETE_CHILD, 0, |_, _| true)?;
        write_alone(&name, entries.as_ptr() as *mut c_void, rights.protected()?)?;
        Ok(true)
    };
    match write() {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(false),
        done => done,
    }
}

/// Takes back what `hold_above` wrote above `path`, and that alone: a folder's own refusal, or a guard, stays.
fn release_above(sid: &Sid, path: &Path) -> io::Result<()> {
    let Some(parent) = path.parent().filter(|parent| parent.is_dir()) else {
        return Ok(());
    };
    let name = wide(&parent.display().to_string());
    let rights = Dacl::read(&name)?;
    let mut changed = false;
    while let Some(index) = rights.find(ACCESS_DENIED_ACE_TYPE, sid, |flags, mask| {
        flags == 0 && mask == FILE_DELETE_CHILD
    })? {
        // SAFETY: the index was just found in this ACL.
        if unsafe { DeleteAce(rights.acl, index) } == 0 {
            return Err(io::Error::last_os_error());
        }
        changed = true;
    }
    if changed {
        write_alone(&name, rights.acl, rights.protected()?)?;
    }
    Ok(())
}

/// Takes `protect` back. It needs nothing but the SID and the path, so it works after a
/// crash, and on a path never protected it changes nothing. What was written above a path that is gone is taken back
/// too.
pub fn unprotect(capability_sid: &str, path: &Path) -> io::Result<()> {
    let sid = Sid::parse(capability_sid)?;
    if !path.exists() {
        return release_above(&sid, path);
    }
    for target in protection_targets(path) {
        unprotect_object(&sid, &target)?;
        release_above(&sid, &target)?;
    }
    Ok(())
}

fn unprotect_object(sid: &Sid, path: &Path) -> io::Result<()> {
    let mut name = wide(&path.display().to_string());
    let dacl = Dacl::read(&name)?;
    let mut changed = false;
    while let Some(index) = dacl.find_deny(sid)? {
        // SAFETY: the index was just found in this ACL.
        if unsafe { DeleteAce(dacl.acl, index) } == 0 {
            return Err(io::Error::last_os_error());
        }
        changed = true;
    }
    if changed {
        write_dacl(&mut name, dacl.acl)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    const CAPABILITY: &str = "S-1-5-21-1111111111-2222222222-3333333333-4444444444";
    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// A folder under the user's profile, labelled medium like a real one; the temp
    /// folder of a test run may be anywhere. It is in one of its own, so that what is
    /// written above a protected folder is not written on the profile.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let home = std::env::var_os("USERPROFILE").expect("USERPROFILE");
            let path = Path::new(&home)
                .join(format!(
                    "seshat-sandboxd-test-{}-{tag}-{n}",
                    std::process::id()
                ))
                .join("in");
            fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = unprotect(CAPABILITY, &self.0);
            let _ = fs::remove_dir_all(self.0.parent().expect("its own folder"));
        }
    }

    fn env() -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        for key in [
            "PATH",
            "Path",
            "SystemRoot",
            "SystemDrive",
            "ComSpec",
            "USERPROFILE",
            "HOME",
        ] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.to_string(), value);
            }
        }
        env
    }

    /// Runs a `cmd` line under the identity. Returns the exit code and what it printed.
    fn run(identity: &ProjectIdentity, line: &str, cwd: &Path) -> (i32, String) {
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let command = format!("\"{comspec}\" /d /c \"{line}\"");
        let mut child = identity
            .launch(&command, &env(), &cwd.display().to_string(), false)
            .expect("launch");
        let mut text = String::new();
        if let Some(mut out) = child.take_stdout() {
            std::io::Read::read_to_string(&mut out, &mut text).ok();
        }
        if let Some(mut err) = child.take_stderr() {
            std::io::Read::read_to_string(&mut err, &mut text).ok();
        }
        (child.wait().expect("wait"), text)
    }

    #[test]
    fn releasing_a_folder_takes_the_mark_off_all_it_holds_but_the_kept_folders() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let place = Dir::new("release");
        let outside = Dir::new("release-outside");
        let kept = place.0.join("kept");
        fs::create_dir_all(&kept).unwrap();
        fs::write(place.0.join("before.txt"), "old").unwrap();
        identity.grant(&place.0).expect("grant");
        identity.grant(&outside.0).expect("grant outside");
        let linked = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(place.0.join("linked"))
            .arg(&outside.0)
            .output()
            .expect("mklink");
        assert!(linked.status.success());
        // Made by a command, which gives them a label of their own, and by the person, who inherits the folder's.
        let (code, text) = run(
            &identity,
            "mkdir made\\deeper && echo old>made\\deeper\\by-command.txt",
            &place.0,
        );
        assert_eq!(code, 0, "{text}");
        fs::write(place.0.join("later.txt"), "old").unwrap();

        release(&place.0, std::slice::from_ref(&kept)).expect("release");

        assert!(!is_marked(&place.0));
        assert!(is_marked(&kept), "a kept folder keeps its mark");
        assert!(is_marked(&outside.0), "a link is not followed");
        let files = [
            "new.txt",
            "before.txt",
            "later.txt",
            "made\\new.txt",
            "made\\deeper\\by-command.txt",
        ];
        for file in files {
            let (code, text) = run(&identity, &format!("echo new>{file}"), &place.0);
            assert_ne!(code, 0, "{file} is still writable: {text}");
        }
        assert_eq!(
            fs::read_to_string(place.0.join("before.txt")).unwrap(),
            "old"
        );
        let (code, text) = run(&identity, "echo x>kept\\still.txt", &place.0);
        assert_eq!(code, 0, "{text}");

        // Marked again, everything in it is writable again: nothing was left with a label of another kind.
        identity.grant(&place.0).expect("grant again");
        for file in files {
            let (code, text) = run(&identity, &format!("echo new>{file}"), &place.0);
            assert_eq!(code, 0, "{file}: {text}");
        }
        release(&place.0.join("gone"), &[]).expect("a folder that is not there is released");
    }

    /// As a folder of a data volume: the account may modify it through a group, and holds no right to change its rights
    /// but its ownership's.
    fn modify_only(folder: &Path) {
        let set = Command::new("icacls")
            .arg(folder)
            .args(["/inheritance:r", "/grant", "*S-1-5-11:(OI)(CI)M", "/q"])
            .output()
            .expect("icacls");
        assert!(set.status.success(), "{set:?}");
        // A new folder may hold entries of its own (an elevated account's, as in CI), which `/inheritance:r` keeps and
        // which would give the account back the rights this folder withholds: the account, administrators, the system.
        let account = format!("*{}", token_user_sid_string().expect("account"));
        let removed = Command::new("icacls")
            .arg(folder)
            .args(["/remove", &account, "*S-1-5-32-544", "*S-1-5-18", "/q"])
            .output()
            .expect("icacls");
        assert!(removed.status.success(), "{removed:?}");
    }

    /// A repository's files that run later, in `folder`.
    fn files_that_run_later(folder: &Path) {
        let hooks = folder.join(".git").join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(hooks.join("pre-commit.sample"), "sample").unwrap();
        fs::write(folder.join(".git").join("config"), "mine").unwrap();
        fs::write(folder.join("SESHAT.md"), "rules").unwrap();
    }

    /// What the guard of `files_that_run_later` is written on, and whether what each holds inherits it.
    const GUARDED_PLACES: [(&str, bool); 5] = [
        ("", false),
        (".git", false),
        (".git\\hooks", true),
        (".git\\config", false),
        ("SESHAT.md", false),
    ];

    /// Nothing of the sandbox is left in the rights of the folder or of what runs later in it.
    fn assert_no_trace(folder: &Path) {
        let more = [(".git\\hooks\\pre-commit.sample", false)];
        for (name, _) in GUARDED_PLACES.iter().chain(&more) {
            let listed = Command::new("icacls")
                .arg(folder.join(name))
                .output()
                .expect("icacls");
            let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
            assert!(
                !listed.contains(CAPABILITY)
                    && !listed.contains("OWNER RIGHTS")
                    && !listed.contains("Low Mandatory"),
                "{name}: {listed}"
            );
        }
    }

    /// Writes the guard's owner entries as the earlier version did: the owner reads the rights, and nothing more.
    fn as_earlier(folder: &Path) {
        for (name, inherited) in GUARDED_PLACES {
            let flags = if inherited { "(OI)(CI)" } else { "" };
            let set = Command::new("icacls")
                .arg(folder.join(name))
                .args(["/grant:r", &format!("*S-1-3-4:{flags}(Rc)"), "/q"])
                .output()
                .expect("icacls");
            assert!(set.status.success(), "{name}: {set:?}");
            assert_eq!(owner_keeps(&folder.join(name)), READ_CONTROL, "{name}");
        }
    }

    /// What the explicit *owner rights* entry of `path` leaves its owner.
    fn owner_keeps(path: &Path) -> u32 {
        let owner = Sid::parse(OWNER_RIGHTS).unwrap();
        let rights = Dacl::read(&wide(&path.display().to_string())).unwrap();
        let found = std::cell::Cell::new(0);
        rights
            .find(ACCESS_ALLOWED_ACE_TYPE, &owner, |flags, mask| {
                if flags & INHERITED_ACE == 0 {
                    found.set(found.get() | mask);
                }
                false
            })
            .unwrap();
        found.get()
    }

    #[test]
    fn the_files_that_run_later_are_guarded_from_a_command_and_stay_the_persons() {
        holds_the_guard(&Dir::new("guard"));
    }

    #[test]
    fn they_are_guarded_too_on_a_folder_the_account_may_only_modify() {
        let work = Dir::new("guard-volume");
        modify_only(&work.0);
        holds_the_guard(&work);
    }

    fn holds_the_guard(work: &Dir) {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        files_that_run_later(&work.0);
        identity.grant(&work.0).expect("grant");
        guard(CAPABILITY, &work.0).expect("guard");
        guard(CAPABILITY, &work.0).expect("guard again");
        let state = || {
            let mut hooks: Vec<String> = fs::read_dir(work.0.join(".git").join("hooks"))
                .map(|found| {
                    found
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            hooks.sort();
            let read = |name: &str| {
                fs::read_to_string(work.0.join(name)).unwrap_or_else(|_| "GONE".to_string())
            };
            (hooks, read(".git\\config"), read("SESHAT.md"))
        };
        let before = state();
        for attempt in [
            "echo x>.git\\hooks\\pre-commit",
            "echo x>.git\\hooks\\pre-commit.sample",
            "echo x>>.git\\config",
            "del /f /q .git\\config",
            "echo y>.git\\new && move /y .git\\new .git\\config",
            "ren .git\\hooks old && mkdir .git\\hooks && echo x>.git\\hooks\\pre-commit",
            "ren .git old && mkdir .git\\hooks && echo x>.git\\config",
            "icacls .git /reset /t /q & del /f /q .git\\config",
            "icacls . /reset /t /q & echo x>>.git\\config & echo obey>SESHAT.md",
            "icacls .git\\config /reset /q & echo x>>.git\\config",
            "del /f /q SESHAT.md & echo obey>SESHAT.md",
            "mklink /h link .git\\config & echo x>>link",
        ]
        .map(str::to_string)
        .into_iter()
        // Through the rights: the owner may change them, and a command is refused that before (23.8m).
        .chain([
            format!("icacls .git\\config /remove:d *{CAPABILITY} /q & echo x>>.git\\config"),
            "icacls .git\\config /grant *S-1-1-0:F /q & echo x>>.git\\config".to_string(),
            "icacls .git\\config /inheritance:r /grant:r *S-1-1-0:F /q & echo x>>.git\\config".to_string(),
            "icacls .git\\hooks /grant *S-1-1-0:(OI)(CI)F /q & echo x>.git\\hooks\\pre-commit".to_string(),
            "icacls .git /remove:g *S-1-3-4 /q & icacls .git /grant *S-1-1-0:(OI)(CI)F /q & ren .git old".to_string(),
            "icacls . /grant *S-1-1-0:(OI)(CI)F /q & echo x>>.git\\config & echo obey>SESHAT.md".to_string(),
            "takeown /f .git\\config & icacls .git\\config /reset /q & echo x>>.git\\config".to_string(),
            "icacls SESHAT.md /setowner *S-1-1-0 /q & echo obey>>SESHAT.md".to_string(),
            "icacls .git\\hooks\\pre-commit.sample /grant *S-1-1-0:F /q & echo x>>.git\\hooks\\pre-commit.sample"
                .to_string(),
        ]) {
            run(&identity, &attempt, &work.0);
            assert_eq!(state(), before, "{attempt}");
        }
        for (name, _) in GUARDED_PLACES {
            let path = work.0.join(name);
            assert_eq!(
                owner_keeps(&path),
                READ_CONTROL | WRITE_DAC_RIGHT,
                "{name}: the owner keeps what owning gives"
            );
        }
        // What Git writes beside them, and the project's own files.
        for allowed in [
            "echo x>.git\\index && ren .git\\index index.lock && del .git\\index.lock",
            "mkdir .git\\refs && echo x>.git\\refs\\main",
            "echo x>file.txt && ren file.txt other.txt && del other.txt",
            "mkdir src && echo x>src\\a && rmdir /s /q src",
        ] {
            let (code, text) = run(&identity, allowed, &work.0);
            assert_eq!(code, 0, "{allowed}: {text}");
        }
        // The person writes them, and changes their rights.
        fs::write(work.0.join(".git").join("config"), "mine, changed").unwrap();
        fs::write(work.0.join(".git").join("hooks").join("post-merge"), "hook").unwrap();
        let changed = Command::new("icacls")
            .arg(work.0.join("SESHAT.md"))
            .args(["/grant", "*S-1-1-0:R", "/q"])
            .output()
            .expect("icacls");
        assert!(changed.status.success(), "{changed:?}");
        // The configuration the person's write replaced would be open; guarded again before a command.
        fs::remove_file(work.0.join(".git").join("config")).unwrap();
        fs::write(work.0.join(".git").join("config"), "new").unwrap();
        guard(CAPABILITY, &work.0).expect("guard the new file");
        run(&identity, "echo x>>.git\\config", &work.0);
        assert_eq!(state().1, "new");

        unguard(CAPABILITY, &work.0).expect("unguard");
        let (code, text) = run(
            &identity,
            "echo x>>.git\\config && echo y>SESHAT.md",
            &work.0,
        );
        assert_eq!(code, 0, "{text}");
        let listed = Command::new("icacls")
            .arg(work.0.join(".git"))
            .output()
            .expect("icacls");
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        assert!(
            !listed.contains(CAPABILITY) && !listed.contains("OWNER RIGHTS"),
            "{listed}"
        );

        // A worktree's `.git` is a file naming where its hooks are; and what the person removed since the guard
        // was written leaves no entry on the folders above.
        fs::remove_dir_all(work.0.join(".git")).unwrap();
        fs::write(work.0.join(".git"), "gitdir: mine").unwrap();
        guard(CAPABILITY, &work.0).expect("guard a worktree");
        for attempt in ["echo gitdir: theirs>.git", "del /f /q .git", "ren .git old"] {
            run(&identity, attempt, &work.0);
            assert_eq!(
                fs::read_to_string(work.0.join(".git")).unwrap(),
                "gitdir: mine",
                "{attempt}"
            );
        }
        fs::remove_file(work.0.join(".git")).unwrap();
        fs::remove_file(work.0.join("SESHAT.md")).unwrap();
        unguard(CAPABILITY, &work.0).expect("unguard what is left");
        let listed = Command::new("icacls")
            .arg(&work.0)
            .output()
            .expect("icacls");
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        assert!(!listed.contains("OWNER RIGHTS"), "{listed}");
    }

    #[test]
    fn switched_off_a_folder_the_account_may_only_modify_keeps_nothing_and_is_prepared_again() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("off-volume");
        modify_only(&work.0);
        files_that_run_later(&work.0);
        assert!(
            crate::folder::prepare(&work.0).expect("prepare"),
            "an entry had to be added"
        );
        guard(CAPABILITY, &work.0).expect("guard");
        let (code, text) = run(&identity, "echo x>made.txt", &work.0);
        assert_eq!(code, 0, "{text}");

        // In the order the host takes: the mark and the account's entry, then the guard.
        crate::folder::release(&work.0, &[], true).expect("release");
        unguard(CAPABILITY, &work.0).expect("unguard");

        assert_no_trace(&work.0);
        let account = token_user_sid_string().expect("account");
        assert!(!has_entry(&work.0, &account).unwrap());
        assert!(
            crate::folder::prepare(&work.0).expect("prepare again"),
            "as the first time"
        );
        guard(CAPABILITY, &work.0).expect("guard again");
        let (code, text) = run(&identity, "echo x>>.git\\config", &work.0);
        assert_ne!(code, 0, "{text}");
        crate::folder::release(&work.0, &[], true).expect("release again");
        unguard(CAPABILITY, &work.0).expect("unguard again");
        assert_no_trace(&work.0);
    }

    #[test]
    fn a_guard_of_an_earlier_version_is_completed_and_never_keeps_the_folder() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let guarded_as_earlier = |folder: &Path| {
            files_that_run_later(folder);
            identity.grant(folder).expect("grant");
            guard(CAPABILITY, folder).expect("guard");
            as_earlier(folder);
        };

        // The next guard, before a command, completes it.
        let next = Dir::new("earlier-next");
        modify_only(&next.0);
        guarded_as_earlier(&next.0);
        guard(CAPABILITY, &next.0).expect("guard again");
        for (name, _) in GUARDED_PLACES {
            let keeps = owner_keeps(&next.0.join(name));
            assert_eq!(keeps, READ_CONTROL | WRITE_DAC_RIGHT, "{name}");
        }
        let (code, text) = run(&identity, "echo x>>.git\\config", &next.0);
        assert_ne!(code, 0, "{text}");

        // Updated and switched off at once: completed while the account's entry still allows it.
        let off = Dir::new("earlier-off");
        modify_only(&off.0);
        guarded_as_earlier(&off.0);
        crate::folder::release(&off.0, &[], true).expect("release");
        unguard(CAPABILITY, &off.0).expect("unguard");
        assert_no_trace(&off.0);

        // A folder kept inside a released one takes its right from that one's entry.
        let around = Dir::new("earlier-kept");
        modify_only(&around.0);
        let kept = around.0.join("kept");
        fs::create_dir(&kept).unwrap();
        identity.grant(&around.0).expect("grant around");
        guarded_as_earlier(&kept);
        crate::folder::release(&around.0, std::slice::from_ref(&kept), true).expect("release");
        unguard(CAPABILITY, &kept).expect("unguard the kept folder");

        // Where marking added no entry, as in the profile, nothing completes it, and it is taken back as it is.
        let profile = Dir::new("earlier-profile");
        guarded_as_earlier(&profile.0);
        crate::folder::release(&profile.0, &[], false).expect("release");
        unguard(CAPABILITY, &profile.0).expect("unguard in the profile");
        assert_no_trace(&profile.0);

        // An owner's entry of the person's own, beside no refusal of the guard's, stays as they wrote it.
        let own = Dir::new("earlier-own");
        let set = Command::new("icacls")
            .arg(&own.0)
            .args(["/grant", "*S-1-3-4:(OI)(CI)(Rc)", "/q"])
            .output()
            .expect("icacls");
        assert!(set.status.success(), "{set:?}");
        protect(CAPABILITY, &own.0.join("none")).expect("nothing there");
        complete_guard(&own.0).expect("complete");
        assert_eq!(owner_keeps(&own.0), READ_CONTROL);

        // Undoing a repair takes the account's entries too.
        let repaired = Dir::new("earlier-repaired");
        modify_only(&repaired.0);
        guarded_as_earlier(&repaired.0);
        crate::folder::unrepair(&repaired.0).expect("unrepair");
        unguard(CAPABILITY, &repaired.0).expect("unguard after the undo");
        assert_no_trace(&repaired.0);
    }

    #[test]
    fn the_entry_marking_adds_for_the_account_is_said_and_taken_back() {
        let place = Dir::new("entry");
        let account = token_user_sid_string().expect("account");
        // As a folder on a data volume: the account may modify it through a group, and not change its label.
        modify_only(&place.0);
        assert!(!has_entry(&place.0, &account).unwrap());
        assert!(mark(&place.0).expect("mark"), "an entry had to be added");
        assert!(has_entry(&place.0, &account).unwrap());
        assert!(!mark(&place.0).expect("mark again"), "added once");
        release(&place.0, &[]).expect("release");
        remove_entry(&place.0).expect("remove");
        assert!(!has_entry(&place.0, &account).unwrap());
        remove_entry(&place.0).expect("nothing left to remove");
        fs::write(place.0.join("still.txt"), "x").expect("the person still writes");

        // Where marking needs no entry, none is said, and the person's own stays: a folder the account has in full, as
        // in the profile.
        let own = Dir::new("entry-own");
        let full = Command::new("icacls")
            .arg(&own.0)
            .args(["/grant", &format!("*{account}:(OI)(CI)F"), "/q"])
            .output()
            .expect("icacls");
        assert!(full.status.success(), "{full:?}");
        assert!(!mark(&own.0).expect("mark"));
        assert!(
            has_entry(&own.0, &account).unwrap(),
            "the person's own stays"
        );
    }

    #[test]
    fn a_command_started_with_input_reads_what_is_written_to_it() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("input");
        identity.grant(&work.0).expect("grant");
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let mut child = identity
            .launch(
                // `set /p` is cmd's own: it reads one line of stdin, no other program involved.
                &format!("\"{comspec}\" /v:on /d /c \"set /p line=& echo got !line!\""),
                &env(),
                &work.0.display().to_string(),
                true,
            )
            .expect("launch");
        let mut stdin = child.take_stdin().expect("a stdin pipe");
        std::io::Write::write_all(&mut stdin, b"line one\r\n").expect("write");
        drop(stdin);
        let mut text = String::new();
        if let Some(mut out) = child.take_stdout() {
            std::io::Read::read_to_string(&mut out, &mut text).ok();
        }
        assert_eq!(child.wait().expect("wait"), 0, "{text}");
        assert!(text.contains("got line one"), "{text}");
    }

    #[test]
    fn a_command_started_without_input_has_no_stdin_pipe() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("noinput");
        identity.grant(&work.0).expect("grant");
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let mut child = identity
            .launch(
                &format!("\"{comspec}\" /v:on /d /c \"set /p line=& echo got [!line!]\""),
                &env(),
                &work.0.display().to_string(),
                false,
            )
            .expect("launch");
        assert!(child.take_stdin().is_none());
        let mut text = String::new();
        if let Some(mut out) = child.take_stdout() {
            std::io::Read::read_to_string(&mut out, &mut text).ok();
        }
        child.wait().expect("the null device ends the read at once");
        // A variable that was never set stays as written: nothing was read.
        assert!(text.contains("got [!line!]"), "{text}");
    }

    #[test]
    fn writes_land_in_the_granted_folder_and_nowhere_else() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("work");
        let outside = Dir::new("outside");
        fs::write(work.0.join("already-there.txt"), "x").unwrap();
        identity.grant(&work.0).expect("grant");

        let (code, _) = run(&identity, "echo ok>new.txt", &work.0);
        assert_eq!(code, 0);
        assert!(work.0.join("new.txt").exists());

        let (code, _) = run(&identity, "echo y>>already-there.txt", &work.0);
        assert_eq!(
            code, 0,
            "a file that existed before the grant must be writable"
        );

        let target = outside.0.join("escaped.txt");
        let (code, text) = run(
            &identity,
            &format!("echo no>\"{}\"", target.display()),
            &work.0,
        );
        assert_ne!(code, 0, "{text}");
        assert!(
            !target.exists(),
            "a write landed outside the granted folder"
        );
    }

    #[test]
    fn a_drive_or_the_profile_is_too_wide_and_a_folder_in_it_is_not() {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").expect("USERPROFILE"));
        assert!(too_wide(&home));
        assert!(too_wide(Path::new(
            &home.display().to_string().to_uppercase()
        )));
        let parent = home.parent().expect("the profile has a parent");
        assert!(too_wide(parent));
        assert!(too_wide(home.ancestors().last().expect("the drive")));

        let inside = Dir::new("wide");
        assert!(!too_wide(&inside.0));
        assert!(!too_wide(Path::new("Z:\\does\\not\\exist")));
    }

    #[test]
    fn a_folder_whose_rights_the_person_may_not_change_is_refused_with_what_to_do() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        // An elevated run holds the privileges this folder withholds.
        if identity.elevated() {
            return;
        }
        let work = Dir::new("notmine");
        let user = token_user_sid_string().expect("the user");
        // As in a folder another account owns: Modify, and no right to change the rights, not even as its owner
        // (`S-1-3-4`, owner rights).
        icacls(
            &work.0,
            &[
                "/inheritance:r",
                "/grant",
                "*S-1-3-4:(OI)(CI)M",
                "/grant",
                &format!("*{user}:(OI)(CI)M"),
                "/Q",
            ],
        )
        .expect("the folder's rights cut down");

        let text = identity
            .grant(&work.0)
            .expect_err("the grant must be refused")
            .to_string();
        let advice = text.find("takeown /f").expect("what to do");
        let detail = text.find("icacls /grant").expect("the detail is kept");
        assert!(advice < detail, "what to do comes first: {text}");
    }

    /// The mark is read from the folder alone; marking it again reaches what was moved into it since.
    #[test]
    fn a_marked_folder_is_known_and_a_grant_leaves_it_as_it_is() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("marked");
        let outside = Dir::new("moved-from");
        fs::write(work.0.join("already-there.txt"), "x").unwrap();
        assert!(!is_marked(&work.0));
        identity.grant(&work.0).expect("grant");
        assert!(is_marked(&work.0));

        // Moved in, a file keeps the label it had: a command cannot write it, and a grant does not walk the folder.
        fs::write(outside.0.join("moved.txt"), "x").unwrap();
        fs::rename(outside.0.join("moved.txt"), work.0.join("moved.txt")).unwrap();
        identity.grant(&work.0).expect("grant again");
        let (code, _) = run(&identity, "echo y>>moved.txt", &work.0);
        assert_ne!(code, 0, "a grant of a marked folder walked it again");
        // Marking it again does.
        mark(&work.0).expect("mark");
        let (code, text) = run(&identity, "echo y>>moved.txt", &work.0);
        assert_eq!(code, 0, "{text}");
    }

    #[test]
    fn granting_too_wide_a_folder_is_refused_and_says_why() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let home = PathBuf::from(std::env::var_os("USERPROFILE").expect("USERPROFILE"));
        let err = identity
            .grant(home.ancestors().last().expect("the drive"))
            .expect_err("a drive must be refused");
        assert!(err.to_string().contains("project folder"), "{err}");
    }

    /// The runtime's pipes to the sidecar are inheritable handles the sidecar received. A
    /// command holding them could forge protocol frames.
    #[test]
    fn a_command_inherits_only_its_own_pipes() {
        use crate::appcontainer::{create_pipe, SecurityAttributes};
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("handles");
        identity.grant(&work.0).expect("grant");

        // An inheritable handle in this process, standing for the protocol pipe.
        let inheritable = SecurityAttributes {
            length: std::mem::size_of::<SecurityAttributes>() as u32,
            descriptor: ptr::null_mut(),
            inherit: 1,
        };
        let (read, write) = create_pipe(&inheritable).expect("pipe");
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let command =
            format!("\"{comspec}\" /d /c \"powershell -NoProfile -Command Start-Sleep 3\"");
        let mut child = identity
            .launch(&command, &env(), &work.0.display().to_string(), false)
            .expect("launch");
        drop(write);

        // End-of-file comes at once unless the command holds a copy of the write end.
        let started = std::time::Instant::now();
        let mut sink = Vec::new();
        std::io::Read::read_to_end(&mut std::fs::File::from(read), &mut sink).ok();
        let held = started.elapsed();
        let finished = std::time::Instant::now();
        assert_eq!(child.wait().expect("wait"), 0, "the command must have run");
        assert!(
            held < std::time::Duration::from_secs(1)
                && finished.elapsed() > std::time::Duration::from_secs(1),
            "the command held an inherited handle for {held:?}, then ran {:?} more",
            finished.elapsed()
        );
    }

    /// Measured before this: a command read the clipboard, captured the screen, and saw the
    /// titles of the user's windows. Nothing from those is read or printed here.
    #[test]
    fn a_command_cannot_reach_the_users_session() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("session");
        identity.grant(&work.0).expect("grant");
        let script = r#"
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class P {
 [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr h);
 [DllImport("user32.dll")] public static extern bool CloseClipboard();
 [DllImport("user32.dll")] public static extern IntPtr GetClipboardData(uint f);
 public delegate bool E(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] public static extern bool EnumWindows(E e, IntPtr l);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr h);
 public static int Titled(){int n=0; EnumWindows((h,l)=>{ if(IsWindowVisible(h)&&GetWindowTextLength(h)>0)n++; return true;},IntPtr.Zero); return n;}
}
'@
$d=$false; if([P]::OpenClipboard([IntPtr]::Zero)){ $d=([P]::GetClipboardData(13) -ne [IntPtr]::Zero); [void][P]::CloseClipboard() }
"clipboard=$d"
"windows=" + [P]::Titled()
$colours=0
try { $b=New-Object Drawing.Bitmap 100,100; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size); $c=@{}; for($x=0;$x -lt 100;$x+=5){for($y=0;$y -lt 100;$y+=5){$c[$b.GetPixel($x,$y).ToArgb()]=1}}; $colours=$c.Count } catch { $colours=0 }
"colours=$colours"
"#;
        fs::write(work.0.join("session.ps1"), script).unwrap();
        let (code, text) = run(
            &identity,
            "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -STA -File session.ps1",
            &work.0,
        );
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("clipboard=False"), "{text}");
        assert!(text.contains("windows=0"), "{text}");
        // A blank private desktop captures as one colour at most.
        let colours: u32 = text
            .split("colours=")
            .nth(1)
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or(u32::MAX);
        assert!(colours <= 1, "{text}");
    }

    /// Runs a `cmd` line let out of the confinement of writes, in `cwd`.
    fn run_out(identity: &ProjectIdentity, line: &str, cwd: &Path) {
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let command = format!("\"{comspec}\" /d /c \"{line}\"");
        let mut child = identity
            .launch_unconfined(&command, &env(), &cwd.display().to_string(), false)
            .expect("launch");
        for out in [child.take_stdout(), child.take_stderr()]
            .into_iter()
            .flatten()
        {
            std::io::Read::read_to_end(&mut std::io::BufReader::new(out), &mut Vec::new()).ok();
        }
        child.wait().expect("wait");
    }

    /// What a folder holds: each path below it, with what each file says.
    fn holds(folder: &Path) -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        let mut pending = vec![folder.to_path_buf()];
        while let Some(path) = pending.pop() {
            for entry in fs::read_dir(&path).expect("read").flatten() {
                let path = entry.path();
                let said = fs::read_to_string(&path).unwrap_or_default();
                if path.is_dir() {
                    pending.push(path.clone());
                }
                found.push((path.strip_prefix(folder).unwrap().to_path_buf(), said));
            }
        }
        found.sort();
        found
    }

    fn refusals(path: &Path) -> u32 {
        let rights = Dacl::read(&wide(&path.display().to_string())).expect("rights");
        rights
            .refused_to(&Sid::parse(CAPABILITY).unwrap())
            .expect("entries")
    }

    fn inherits_nothing(path: &Path) -> bool {
        let rights = Dacl::read(&wide(&path.display().to_string())).expect("rights");
        rights.protected().expect("control")
    }

    #[test]
    fn a_protected_path_is_neither_changed_nor_removed_through_the_folder_above() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let place = Dir::new("changed");
        let secrets = place.0.join("secrets");
        let token = place.0.join("token.txt");
        fs::create_dir(&secrets).unwrap();
        fs::write(secrets.join("key"), "HIDDEN").unwrap();
        fs::write(&token, "HIDDEN").unwrap();
        for path in [&secrets, &token] {
            protect(CAPABILITY, path).expect("protect");
        }
        // Commands write the folder that holds them, as a project does.
        identity.grant(&place.0).expect("grant");

        let attempts = [
            "echo changed>secrets\\key",
            "echo new>secrets\\new",
            "mkdir secrets\\folder",
            "powershell -NoProfile -NonInteractive -Command Remove-Item -Force secrets\\key",
            "echo new>tmp& move /y tmp secrets\\key",
            "ren secrets\\key other",
            "ren secrets taken",
            "rmdir /s /q secrets",
            "echo changed>token.txt",
            "del /f /q token.txt",
            "echo new>tmp& move /y tmp token.txt",
            "ren token.txt taken.txt",
        ];
        for (let_out, label) in [(false, "confined"), (true, "let out")] {
            let ran = |line: &str| {
                if let_out {
                    run_out(&identity, line, &place.0);
                } else {
                    run(&identity, line, &place.0);
                }
            };
            for line in attempts {
                ran(line);
                assert_eq!(
                    holds(&secrets),
                    [(PathBuf::from("key"), "HIDDEN".to_string())],
                    "{label}: {line}"
                );
                assert_eq!(
                    fs::read_to_string(&token).ok().as_deref(),
                    Some("HIDDEN"),
                    "{label}: {line}"
                );
            }
            // Beside them, what a command does goes on working.
            ran("echo made>made.txt& echo new>tmp& move /y tmp made.txt& ren made.txt kept.txt& mkdir sub");
            assert_eq!(
                fs::read_to_string(place.0.join("kept.txt")).unwrap().trim(),
                "new",
                "{label}"
            );
            ran("del /f /q kept.txt& rmdir sub");
            assert!(
                !place.0.join("kept.txt").exists() && !place.0.join("sub").exists(),
                "{label}"
            );
        }

        // The person is not concerned.
        fs::write(secrets.join("key"), "mine").unwrap();
        fs::write(place.0.join("tmp"), "mine").unwrap();
        fs::rename(place.0.join("tmp"), &token).expect("replace");
        fs::remove_file(secrets.join("key")).expect("delete");
        fs::rename(&secrets, place.0.join("moved")).expect("rename");
    }

    #[test]
    fn a_refusal_is_written_completed_and_taken_back_on_the_path_and_above_it() {
        let place = Dir::new("entries");
        let folder = place.0.join("secrets");
        let file = place.0.join("token.txt");
        fs::create_dir(&folder).unwrap();
        fs::write(&file, "HIDDEN").unwrap();
        // The folder above takes nothing from higher, as a profile does.
        icacls(&place.0, &["/inheritance:d", "/Q"]).expect("protected");
        assert!(inherits_nothing(&place.0));

        let count = |path: &Path| {
            Dacl::read(&wide(&path.display().to_string()))
                .unwrap()
                .size()
                .unwrap()
                .ace_count
        };
        // As an earlier version wrote it: the reads alone, with one more right a guard of the path would have refused.
        let sid = Sid::parse(CAPABILITY).unwrap();
        let mut name = wide(&folder.display().to_string());
        let old = Dacl::read(&name).unwrap();
        let both = u32::from(OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE);
        let entries = old
            .with_deny(
                &sid,
                FILE_READ_DATA | WRITE_OWNER_RIGHT,
                both,
                |inherited, _| !inherited,
            )
            .unwrap();
        write_dacl(&mut name, entries.as_ptr() as *mut c_void).unwrap();
        assert_eq!(refusals(&folder), FILE_READ_DATA | WRITE_OWNER_RIGHT);
        let earlier = count(&folder);

        assert!(restore(CAPABILITY, &folder).unwrap(), "completed");
        assert_eq!(refusals(&folder), REFUSED | WRITE_OWNER_RIGHT);
        assert_eq!(count(&folder), earlier, "replaced, not doubled");
        assert_eq!(refusals(&place.0), FILE_DELETE_CHILD);
        assert!(
            inherits_nothing(&place.0),
            "it takes nothing from above still"
        );
        let (on_folder, above) = (count(&folder), count(&place.0));
        assert!(
            !restore(CAPABILITY, &folder).unwrap(),
            "nothing more to write"
        );
        // A second path under the same folder adds no second entry there.
        assert!(restore(CAPABILITY, &file).unwrap());
        assert_eq!(count(&place.0), above);
        assert_eq!(count(&folder), on_folder);

        // Taken back one at a time: the folder above is written again for the path that stays.
        unprotect(CAPABILITY, &file).expect("unprotect");
        assert_eq!((refusals(&file), refusals(&place.0)), (0, 0));
        assert!(restore(CAPABILITY, &folder).unwrap(), "above, again");
        // A path that is gone leaves nothing above it either.
        fs::remove_dir(&folder).expect("the person removes it");
        unprotect(CAPABILITY, &folder).expect("unprotect");
        assert_eq!(refusals(&place.0), 0);
        assert!(inherits_nothing(&place.0));
    }

    #[test]
    fn a_path_is_protected_though_the_rights_of_the_folder_above_may_not_be_changed() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        // An elevated run holds the privileges this folder withholds.
        if identity.elevated() {
            return;
        }
        let place = Dir::new("above-notmine");
        let file = place.0.join("token.txt");
        fs::write(&file, "HIDDEN").unwrap();
        let user = token_user_sid_string().expect("the user");
        icacls(&file, &["/grant", &format!("*{user}:F"), "/Q"]).expect("the file is the person's");
        icacls(
            &place.0,
            &[
                "/inheritance:r",
                "/grant",
                "*S-1-3-4:(OI)(CI)M",
                "/grant",
                &format!("*{user}:(OI)(CI)M"),
                "/Q",
            ],
        )
        .expect("the folder's rights cut down");

        protect(CAPABILITY, &file).expect("protect");
        assert_eq!(refusals(&file), REFUSED);
        assert_eq!(refusals(&place.0), 0);
        assert!(!restore(CAPABILITY, &file).unwrap(), "nothing it can write");
        unprotect(CAPABILITY, &file).expect("unprotect");
    }

    #[test]
    fn protecting_a_junction_also_protects_what_it_leads_to() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("junction-work");
        identity.grant(&work.0).expect("grant");
        let secret = Dir::new("junction-secret");
        fs::write(secret.0.join("key.txt"), "HIDDEN").unwrap();
        let parent = Dir::new("junction-parent");
        let junction = parent.0.join("linked");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&secret.0)
            .stdout(Stdio::null())
            .status()
            .expect("mklink");
        assert!(made.success());

        protect(CAPABILITY, &junction).expect("protect");
        for read in [junction.join("key.txt"), secret.0.join("key.txt")] {
            let (code, text) = run(&identity, &format!("type \"{}\"", read.display()), &work.0);
            assert_ne!(code, 0, "{} was read: {text}", read.display());
        }
        assert_eq!(
            fs::read_to_string(secret.0.join("key.txt")).unwrap(),
            "HIDDEN",
            "the user is not affected"
        );

        unprotect(CAPABILITY, &junction).expect("unprotect");
        let (code, text) = run(
            &identity,
            &format!("type \"{}\"", secret.0.join("key.txt").display()),
            &work.0,
        );
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("HIDDEN"), "{text}");
        let _ = fs::remove_dir(&junction);
    }

    #[test]
    fn a_junction_planted_by_a_command_does_not_reach_a_protected_folder() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("planted-work");
        identity.grant(&work.0).expect("grant");
        let secret = Dir::new("planted-secret");
        fs::write(secret.0.join("key.txt"), "HIDDEN").unwrap();
        protect(CAPABILITY, &secret.0).expect("protect");

        let _ = run(
            &identity,
            &format!("mklink /J planted \"{}\"", secret.0.display()),
            &work.0,
        );
        let (code, text) = run(&identity, "type planted\\key.txt", &work.0);
        assert_ne!(code, 0, "{text}");
        assert!(!text.contains("HIDDEN"), "{text}");
        let _ = fs::remove_dir(work.0.join("planted"));
    }

    #[test]
    fn a_protected_folder_is_refused_to_the_command_and_not_to_the_user() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("reader");
        let secrets = Dir::new("secrets");
        let secret = secrets.0.join("id_rsa");
        fs::write(&secret, "SECRET").unwrap();
        identity.grant(&work.0).expect("grant");

        let (code, text) = run(
            &identity,
            &format!("type \"{}\"", secret.display()),
            &work.0,
        );
        assert_eq!(code, 0, "readable before it is protected: {text}");

        protect(CAPABILITY, &secrets.0).expect("protect");
        protect(CAPABILITY, &secrets.0).expect("protecting twice changes nothing");
        let (code, text) = run(
            &identity,
            &format!("type \"{}\"", secret.display()),
            &work.0,
        );
        assert_ne!(code, 0, "a protected file was read");
        assert!(!text.contains("SECRET"), "{text}");
        assert_eq!(
            fs::read_to_string(&secret).unwrap(),
            "SECRET",
            "the user must still read it"
        );

        unprotect(CAPABILITY, &secrets.0).expect("unprotect");
        let (code, text) = run(
            &identity,
            &format!("type \"{}\"", secret.display()),
            &work.0,
        );
        assert_eq!(code, 0, "unprotect must give it back: {text}");
    }

    #[test]
    fn protecting_a_single_file_works_and_a_missing_path_is_skipped() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("reader-file");
        let folder = Dir::new("file-owner");
        let file = folder.0.join(".git-credentials");
        fs::write(&file, "SECRET").unwrap();
        identity.grant(&work.0).expect("grant");

        protect(CAPABILITY, &file).expect("protect a file");
        let (code, text) = run(&identity, &format!("type \"{}\"", file.display()), &work.0);
        assert_ne!(code, 0, "{text}");
        unprotect(CAPABILITY, &file).expect("unprotect a file");

        protect(CAPABILITY, &folder.0.join("does-not-exist"))
            .expect("a missing path is not an error");
    }

    #[test]
    fn a_folder_below_a_protected_one_is_neither_written_nor_read() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let config = Dir::new("config");
        fs::write(config.0.join("credentials"), "SECRET").unwrap();
        let workspace = config.0.join("workspaces").join("w1");
        fs::create_dir_all(&workspace).unwrap();
        protect(CAPABILITY, &config.0).expect("protect");
        identity.grant(&workspace).expect("grant");

        // Nor does a session run a command there (`confinement`).
        let (code, text) = run(&identity, "echo ok>in.txt", &workspace);
        assert_ne!(code, 0, "{text}");
        assert!(!workspace.join("in.txt").exists());
        let (code, text) = run(
            &identity,
            &format!("type \"{}\"", config.0.join("credentials").display()),
            &workspace,
        );
        assert_ne!(code, 0, "{text}");
    }

    /// The spike measured this on a plain low-integrity token; this is the final one.
    #[test]
    fn a_detached_grandchild_does_not_outlive_the_job() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("job");
        identity.grant(&work.0).expect("grant");
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        // A grandchild started detached with `start`, which writes after a delay.
        let line = "start /b cmd /c \"ping -n 5 127.0.0.1 >nul & echo late>late.txt\" & ping -n 30 127.0.0.1 >nul";
        let mut child = identity
            .launch(
                &format!("\"{comspec}\" /d /c \"{line}\""),
                &env(),
                &work.0.display().to_string(),
                false,
            )
            .expect("launch");
        std::thread::sleep(std::time::Duration::from_secs(1));
        child.terminate();
        std::thread::sleep(std::time::Duration::from_secs(6));
        assert!(
            !work.0.join("late.txt").exists(),
            "the grandchild outlived the job"
        );
    }

    #[test]
    fn git_bash_runs_a_real_script_from_its_private_copy() {
        let Some(bash) = ["C:\\Program Files\\Git\\bin\\bash.exe"]
            .into_iter()
            .find(|p| Path::new(p).is_file())
        else {
            return; // No Git Bash on this machine: nothing to measure.
        };
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("bash");
        identity.grant(&work.0).expect("grant");
        if identity.elevated() {
            // CI runs elevated: there the shell must refuse, and say why.
            let err = identity
                .shell(bash, "")
                .expect_err("Git Bash cannot run elevated");
            assert!(err.to_string().contains("administrator"), "{err}");
            return;
        }
        let (program, bin) = identity.shell(bash, "").expect("private copy");
        assert_ne!(program, bash);
        let bin = bin.expect("a folder for PATH");

        let mut environment = env();
        let path = environment
            .remove("PATH")
            .or_else(|| environment.remove("Path"))
            .unwrap_or_default();
        environment.insert("PATH".to_string(), format!("{bin};{path}"));
        let line = format!("\"{program}\" -c \"echo hi | tr a-z A-Z > out.txt\"");
        let mut child = identity
            .launch(&line, &environment, &work.0.display().to_string(), false)
            .expect("launch");
        let mut said = String::new();
        if let Some(mut err) = child.take_stderr() {
            std::io::Read::read_to_string(&mut err, &mut said).ok();
        }
        assert_eq!(child.wait().expect("wait"), 0, "bash said: {said}");
        assert_eq!(
            fs::read_to_string(work.0.join("out.txt")).unwrap().trim(),
            "HI"
        );
    }

    #[test]
    fn git_runs_its_hooks_and_reaches_a_repository_on_the_disk() {
        let mut environment = env();
        let path = environment
            .remove("PATH")
            .or_else(|| environment.remove("Path"))
            .unwrap_or_default();
        // Nothing to try without Git for Windows.
        if git_install(&path).is_none() {
            return;
        }
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let comspec = std::env::var("ComSpec").expect("ComSpec");
        let (_, first) = identity.shell(&comspec, &path).expect("the copy");
        let first = first.expect("Git put first");
        environment.insert("PATH".to_string(), format!("{first};{path}"));
        let work = Dir::new("git-copy");
        identity.grant(&work.0).expect("grant");
        fs::create_dir_all(work.0.join("hooks")).unwrap();
        fs::write(
            work.0.join("hooks").join("pre-commit"),
            "#!/bin/sh\necho from-hook | grep hook >&2\n",
        )
        .unwrap();
        let git = "git -c user.name=a -c user.email=a@example.invalid";
        let line = format!(
            "git init -q --bare remote.git && git init -q app && cd app && {git} -c core.hooksPath=../hooks commit -q --allow-empty -m a 2>&1 && git push -q ../remote.git HEAD:main 2>&1 && git fetch -q ../remote.git main 2>&1 && git -c alias.hi=!\"echo alias-ran\" hi"
        );
        let command = format!("\"{comspec}\" /d /c \"{line}\"");
        let mut child = identity
            .launch(&command, &environment, &work.0.display().to_string(), false)
            .expect("launch");
        let mut text = String::new();
        if let Some(mut out) = child.take_stdout() {
            std::io::Read::read_to_string(&mut out, &mut text).ok();
        }
        if let Some(mut err) = child.take_stderr() {
            std::io::Read::read_to_string(&mut err, &mut text).ok();
        }
        assert_eq!(child.wait().expect("wait"), 0, "{text}");
        assert!(
            text.contains("from-hook") && text.contains("alias-ran"),
            "{text}"
        );
    }

    #[test]
    fn only_git_bash_is_replaced() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let (program, bin) = identity
            .shell("C:\\Windows\\System32\\cmd.exe", "")
            .unwrap();
        assert_eq!(program, "C:\\Windows\\System32\\cmd.exe");
        assert!(bin.is_none());
        assert_eq!(msys_install(Path::new("D:\\elsewhere\\bash.exe")), None);
    }

    #[test]
    fn git_is_told_its_tls_after_what_the_client_tells_it() {
        let mut client = BTreeMap::new();
        client.insert("git_config_count".to_string(), "1".to_string());
        client.insert("GIT_CONFIG_KEY_0".to_string(), "user.name".to_string());
        client.insert("GIT_CONFIG_VALUE_0".to_string(), "A".to_string());
        let out = with_git_settings(&client, &CONFINED_GIT);
        let at = |key: &str| out.get(key).map(String::as_str);
        assert_eq!(at("GIT_CONFIG_COUNT"), Some("3"));
        assert_eq!(at("GIT_CONFIG_KEY_0"), Some("user.name"));
        assert_eq!(at("GIT_CONFIG_KEY_1"), Some("http.sslBackend"));
        assert_eq!(at("GIT_CONFIG_VALUE_1"), Some("openssl"));
        assert_eq!(at("GIT_CONFIG_KEY_2"), Some("credential.helper"));
        assert_eq!(at("GIT_CONFIG_VALUE_2"), Some(""));
        assert!(!out.contains_key("git_config_count"));
        let let_out = with_git_settings(&BTreeMap::new(), &CONFINED_GIT[..1]);
        assert_eq!(
            let_out.get("GIT_CONFIG_COUNT").map(String::as_str),
            Some("1")
        );
        assert!(!let_out.values().any(|value| value == "credential.helper"));
    }

    #[test]
    fn cargo_reads_the_persons_folder_offline_when_there_is_one() {
        let profile = Dir::new("cargo-profile");
        let mut env = BTreeMap::new();
        env.insert("USERPROFILE".to_string(), profile.0.display().to_string());
        env.insert("CARGO_HOME".to_string(), "C:\\scratch\\cargo".to_string());
        assert_eq!(with_cargo(&env), env, "none yet: the sandbox's own");
        fs::create_dir(profile.0.join(".cargo")).unwrap();
        let out = with_cargo(&env);
        assert_eq!(
            out.get("CARGO_HOME"),
            Some(&profile.0.join(".cargo").display().to_string())
        );
        assert_eq!(
            out.get("CARGO_NET_OFFLINE").map(String::as_str),
            Some("true")
        );
    }

    #[test]
    fn the_scratch_folders_are_writable_and_replace_what_the_client_sent() {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("scratch");
        identity.grant(&work.0).expect("grant");
        let (code, text) = run(
            &identity,
            "echo x>\"%TEMP%\\seshat-test.txt\" && del \"%TEMP%\\seshat-test.txt\"",
            &work.0,
        );
        assert_eq!(code, 0, "{text}");

        // A command is started with Cargo building in the sandbox's folder (23.10).
        let (_, text) = run(&identity, "echo %CARGO_TARGET_DIR%", &work.0);
        assert!(text.contains("cargo-target"), "{text}");

        let mut client = BTreeMap::new();
        client.insert("temp".to_string(), "C:\\real".to_string());
        client.insert("KEPT".to_string(), "yes".to_string());
        let out = with_scratch(&client, Path::new("C:\\scratch"));
        assert!(!out.contains_key("temp"));
        assert_eq!(
            out.get("PIP_CACHE_DIR").map(String::as_str),
            Some("C:\\scratch\\pip-cache")
        );
        assert_eq!(
            out.get("TEMP").map(String::as_str),
            Some("C:\\scratch\\tmp")
        );
        // .NET and Poetry look for the profile's folders unless told (24.14).
        for (name, value) in [
            ("DOTNET_CLI_HOME", "C:\\scratch\\dotnet"),
            ("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false"),
            ("POETRY_CACHE_DIR", "C:\\scratch\\poetry-cache"),
            ("VIRTUALENV_OVERRIDE_APP_DATA", "C:\\scratch\\virtualenv"),
        ] {
            assert_eq!(out.get(name).map(String::as_str), Some(value), "{name}");
        }
        assert!(
            !out.contains_key("NUGET_PACKAGES"),
            "the person's packages are read"
        );
        assert_eq!(out.get("KEPT").map(String::as_str), Some("yes"));
    }
    /// A project with a file at its root, sources, and a heavy folder; one file at the root keeps rights of its own.
    fn in_parts(folder: &Path) {
        for name in ["src", "node_modules"] {
            fs::create_dir_all(folder.join(name)).unwrap();
            fs::write(folder.join(name).join("held.txt"), "x").unwrap();
        }
        fs::write(folder.join("root.txt"), "x").unwrap();
        fs::write(folder.join("closed.txt"), "x").unwrap();
        let set = Command::new("icacls")
            .arg(folder.join("closed.txt"))
            .arg("/inheritance:d")
            .output()
            .expect("icacls");
        assert!(set.status.success(), "{set:?}");
    }

    fn rights_of(path: &Path) -> String {
        let listed = Command::new("icacls").arg(path).output().expect("icacls");
        String::from_utf8_lossy(&listed.stdout).into_owned()
    }

    fn marked_alone_then_in_parts(work: &Dir, data_volume: bool) {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let (root, src, heavy) = (&work.0, work.0.join("src"), work.0.join("node_modules"));
        let closed_before = rights_of(&root.join("closed.txt"));
        let below_before = rights_of(&src.join("held.txt"));
        assert_eq!(mark_alone(root).expect("alone"), data_volume);
        assert_eq!(rights_of(&src.join("held.txt")), below_before, "not walked");
        assert!(
            !mark_alone(root).expect("alone again"),
            "the entry is added once"
        );
        assert!(is_marked(root));
        assert!(
            !is_marked(&src) && !is_marked(&heavy),
            "nothing is handed down"
        );

        let writes = |line: &str| run(&identity, line, root).0 == 0;
        assert!(writes("echo y>>root.txt"), "a file of the folder");
        assert!(
            writes("echo y>made.txt && mkdir made && echo y>made\\inside.txt"),
            "what is made there"
        );
        for refused in [
            "echo y>>src\\held.txt",
            "echo y>src\\new.txt",
            "echo y>>node_modules\\held.txt",
        ] {
            assert!(!writes(refused), "{refused}");
        }
        if data_volume {
            // One whose inheritance is switched off is left as it was.
            assert!(!writes("echo y>>closed.txt"));
            assert_eq!(rights_of(&root.join("closed.txt")), closed_before);
        }

        let part = mark(&src).expect("a part");
        assert!(writes("echo y>>src\\held.txt && echo y>src\\new.txt"));
        assert!(
            !writes("echo y>>node_modules\\held.txt"),
            "the heavy folder waits"
        );

        // Switched off: the folder, then each part with its entry.
        crate::folder::release(root, &[], data_volume).expect("release");
        crate::folder::release(&src, &[], part).expect("release the part");
        for name in [
            "",
            "root.txt",
            "made.txt",
            "made",
            "src",
            "src\\held.txt",
            "node_modules",
        ] {
            let listed = rights_of(&root.join(name));
            assert!(!listed.contains("Low Mandatory"), "{name}: {listed}");
        }
        if data_volume {
            let user = token_user_sid_string().expect("user");
            for name in ["", "root.txt", "src", "src\\held.txt"] {
                assert!(
                    !has_entry(&root.join(name), &user).expect("rights"),
                    "{name}"
                );
            }
            let listed = rights_of(&root.join("root.txt"));
            assert_eq!(
                listed.matches("(F)").count(),
                rights_of(&root.join("node_modules").join("held.txt"))
                    .matches("(F)")
                    .count(),
                "{listed}"
            );
        }
    }

    #[test]
    fn a_folder_marked_by_itself_hands_nothing_down_and_is_taken_back_whole() {
        let work = Dir::new("alone");
        in_parts(&work.0);
        marked_alone_then_in_parts(&work, false);
    }

    #[test]
    fn so_is_one_the_account_may_only_modify_its_files_made_to_inherit_again() {
        let work = Dir::new("alone-data");
        modify_only(&work.0);
        in_parts(&work.0);
        marked_alone_then_in_parts(&work, true);
    }

    #[test]
    fn a_folder_too_wide_is_not_marked_by_itself_either() {
        let home = std::env::var("USERPROFILE").expect("USERPROFILE");
        let why = mark_alone(Path::new(&home))
            .expect_err("refused")
            .to_string();
        assert!(
            why.contains("holds a whole drive or the user's profile"),
            "{why}"
        );
    }

    /// A program of the person's: a copy of the command interpreter, which says at what level it runs.
    fn a_program(at: &Path) {
        fs::create_dir_all(at.parent().expect("a folder")).unwrap();
        fs::copy(std::env::var("ComSpec").expect("ComSpec"), at).expect("a program");
    }

    /// The level the person's own start of `program` runs at.
    fn started_at(program: &Path) -> &'static str {
        let out = Command::new(program)
            // Windows' own: another `whoami` may come first on a path.
            .args(["/d", "/c", r"%SystemRoot%\System32\whoami.exe /groups"])
            .output()
            .expect("the program");
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        match (
            out.contains("Low Mandatory Level"),
            out.contains("Medium Mandatory Level"),
        ) {
            (true, false) => "low",
            (false, true) => "medium",
            _ => panic!("no level said: {out}"),
        }
    }

    fn the_programs_there_before_keep_the_persons_level(data_volume: bool) {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("programs");
        let outside = Dir::new("programs-outside");
        if data_volume {
            modify_only(&work.0);
        }
        let root = work.0.clone();
        let there = [
            "tool.exe",
            "bin\\deep\\Other.EXE",
            "bin\\a.com",
            "bin\\b.scr",
        ];
        for name in there {
            a_program(&root.join(name));
        }
        fs::write(root.join("bin").join("notes.txt"), "x").unwrap();
        a_program(&outside.0.join("away.exe"));
        let linked = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.join("linked"))
            .arg(&outside.0)
            .output()
            .expect("mklink");
        assert!(linked.status.success());
        // One that has a label of its own keeps it, and one in a folder marked already is not raised.
        a_program(&root.join("own.exe"));
        let set = Command::new("icacls")
            .arg(root.join("own.exe"))
            .args(["/setintegritylevel", "low", "/q"])
            .output()
            .expect("icacls");
        if !data_volume {
            assert!(set.status.success(), "{set:?}");
        }
        a_program(&outside.0.join("moved.exe"));
        fs::create_dir(root.join("marked")).unwrap();
        mark(&root.join("marked")).expect("a folder marked already");
        fs::rename(
            outside.0.join("moved.exe"),
            root.join("marked").join("moved.exe"),
        )
        .unwrap();

        let entry = mark(&root).expect("mark");
        assert_eq!(entry, data_volume);

        for name in there {
            let listed = rights_of(&root.join(name));
            assert!(listed.contains("Medium Mandatory"), "{name}: {listed}");
        }
        assert!(rights_of(&root.join("bin").join("notes.txt")).contains("Low Mandatory"));
        assert!(!rights_of(&outside.0.join("away.exe")).contains("Mandatory"));
        assert!(!rights_of(&root.join("marked").join("moved.exe")).contains("Medium Mandatory"));
        if !data_volume {
            assert!(rights_of(&root.join("own.exe")).contains("Low Mandatory"));
        }
        assert_eq!(started_at(&root.join("tool.exe")), "medium");
        let writes = |line: &str| run(&identity, line, &root).0 == 0;
        assert!(!writes("echo y>>tool.exe"), "the person's program");
        assert!(writes("echo y>>bin\\notes.txt"));
        assert!(writes("copy tool.exe made.exe"), "a program of a command's");
        assert_eq!(started_at(&root.join("made.exe")), "low");

        // Marked again, nothing found there is raised, and what was keeps its level.
        a_program(&root.join("built.exe"));
        a_program(&outside.0.join("late.exe"));
        fs::rename(outside.0.join("late.exe"), root.join("late.exe")).unwrap();
        mark(&root).expect("again");
        assert!(!rights_of(&root.join("late.exe")).contains("Medium Mandatory"));
        assert_eq!(started_at(&root.join("built.exe")), "low");
        assert_eq!(started_at(&root.join("made.exe")), "low");
        assert_eq!(started_at(&root.join("tool.exe")), "medium");

        crate::folder::release(&root, &[], entry).expect("release");
        for name in ["tool.exe", "bin\\deep\\Other.EXE", "made.exe", "built.exe"] {
            let listed = rights_of(&root.join(name));
            assert!(!listed.contains("Mandatory"), "{name}: {listed}");
        }
    }

    #[test]
    fn the_programs_there_before_a_folder_is_marked_stay_the_persons() {
        the_programs_there_before_keep_the_persons_level(false);
    }

    #[test]
    fn so_do_those_of_a_folder_the_account_may_only_modify() {
        the_programs_there_before_keep_the_persons_level(true);
    }

    fn marked_alone_its_programs_keep_the_persons_level(data_volume: bool) {
        let identity = ProjectIdentity::create(CAPABILITY).expect("identity");
        let work = Dir::new("programs-alone");
        let outside = Dir::new("programs-alone-outside");
        if data_volume {
            modify_only(&work.0);
        }
        let root = work.0.clone();
        a_program(&root.join("tool.exe"));
        fs::write(root.join("root.txt"), "x").unwrap();
        let entry = mark_alone(&root).expect("alone");
        assert!(rights_of(&root.join("tool.exe")).contains("Medium Mandatory"));
        assert!(rights_of(&root.join("root.txt")).contains("Low Mandatory"));
        assert_eq!(started_at(&root.join("tool.exe")), "medium");
        let writes = |line: &str| run(&identity, line, &root).0 == 0;
        assert!(!writes("echo y>>tool.exe"));
        assert!(writes("echo y>>root.txt && copy tool.exe made.exe"));

        a_program(&root.join("built.exe"));
        a_program(&outside.0.join("late.exe"));
        fs::rename(outside.0.join("late.exe"), root.join("late.exe")).unwrap();
        mark_alone(&root).expect("alone again");
        assert!(!rights_of(&root.join("late.exe")).contains("Medium Mandatory"));
        for (name, level) in [
            ("tool.exe", "medium"),
            ("made.exe", "low"),
            ("built.exe", "low"),
        ] {
            assert_eq!(started_at(&root.join(name)), level, "{name}");
        }
        crate::folder::release(&root, &[], entry).expect("release");
        assert!(!rights_of(&root.join("tool.exe")).contains("Mandatory"));
    }

    #[test]
    fn a_folder_marked_by_itself_leaves_its_programs_the_persons() {
        marked_alone_its_programs_keep_the_persons_level(false);
    }

    #[test]
    fn so_does_one_the_account_may_only_modify() {
        marked_alone_its_programs_keep_the_persons_level(true);
    }

    #[test]
    fn cargo_builds_into_a_folder_of_the_sandbox_one_for_each_workspace() {
        let work = Dir::new("workspace");
        let scratch = Path::new(r"C:\scratch");
        fs::create_dir_all(work.0.join("crates").join("one")).unwrap();
        fs::write(work.0.join("Cargo.lock"), "").unwrap();
        fs::write(work.0.join("crates").join("one").join("Cargo.lock"), "").unwrap();
        let mut env = BTreeMap::new();
        env.insert("Cargo_Target_Dir".to_string(), r"D:\elsewhere".to_string());
        env.insert("KEPT".to_string(), "1".to_string());
        let of = |dir: &Path| with_build_folder(&env, scratch, dir);
        let top = of(&work.0);
        let folder = &top["CARGO_TARGET_DIR"];
        assert!(
            folder.starts_with(r"C:\scratch\cargo-target\in-"),
            "{folder}"
        );
        assert_eq!(top.len(), 2, "what the client sent is replaced: {top:?}");
        // The whole workspace shares it, whatever the folder of the command and its case.
        assert_eq!(of(&work.0.join("crates").join("one")), top);
        let shouted = PathBuf::from(work.0.display().to_string().to_uppercase());
        assert_eq!(
            &of(&shouted)["CARGO_TARGET_DIR"].to_lowercase(),
            &folder.to_lowercase()
        );
        // Another folder of the same name is another's.
        let other = Dir::new("workspace-other");
        assert_ne!(of(&other.0)["CARGO_TARGET_DIR"], *folder);
    }
}
