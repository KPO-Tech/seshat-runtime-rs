//! A headless Chrome or Edge already on the machine, driven over the `DevTools` protocol : for
//! `web_fetch` (pages that need JavaScript) and for the `browser_*` tools the agent drives. It is spoken to over two
//! pipes this program holds, and listens on no port (23.8h; on Windows once a launcher is named,
//! [`Browser::set_pipe_launcher`]).
//!
//! The browser never reaches the network itself. Every request a page makes (the page, its scripts, their XHR) is paused
//! and answered through the host's own [`EgressClient`](seshat_core_egress::EgressClient), so the egress policy, and the
//! refusal of local addresses for an address a model chose, hold for all of them. What is not paused cannot leave either:
//! its own name resolution maps every host to nothing, and every address goes to a proxy that is not there.

mod actions;
mod bidi;
mod cdp;
mod challenge;
mod gate;
mod inspect;
mod live;
mod page;
mod render;
mod session;
mod tools;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::{Child, ChildStderr, Command};
use tokio::time::{Instant, sleep, timeout};

use cdp::Cdp;
pub use live::{BrowserView, BrowserWatch, PersonInput, PersonReply, PointerPhase, ViewFrame, ViewPage, WatchEvent};
use page::Link;
pub use page::NetworkPreset;
pub use session::BrowserSessions;

pub use tools::BROWSER_TOOLS;

/// How long the browser stays open with nothing to render before it is stopped.
const IDLE: Duration = Duration::from_mins(5);
/// How long the browser may take to start.
const START: Duration = Duration::from_secs(20);

/// A browser (the Chromium family over `DevTools`, or Firefox over `WebDriver BiDi`), started on first use and stopped
/// after five minutes with no page open, or when the last clone is dropped. Cheap to clone: clones share the one
/// browser.
#[derive(Clone)]
pub struct Browser {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser")
            .field("executable", &self.inner.executable)
            .finish_non_exhaustive()
    }
}

struct Inner {
    executable: PathBuf,
    /// The program that starts the browser on pipes, where the system needs one ([`Browser::set_pipe_launcher`]).
    launcher: Mutex<Option<PathBuf>>,
    /// A profile that lasts between starts; `None`: a temporary one, removed when the browser stops.
    profile: Option<PathBuf>,
    /// The address of the app's browser the engine is attached to (14.10d2), instead of one it starts.
    attached: Option<String>,
    /// In a window the person sees, instead of headless.
    shown: bool,
    running: tokio::sync::Mutex<Option<Running>>,
}

/// A browser that is running, and its connection.
struct Running {
    link: Link,
    /// `None` for the app's browser: the engine started nothing, and ends nothing but its connection.
    child: Option<Child>,
    profile: PathBuf,
    /// Whether the profile is removed when the browser stops.
    temporary: bool,
    usage: Arc<Usage>,
}

#[derive(Default)]
struct Usage {
    active: AtomicUsize,
    last: Mutex<Option<Instant>>,
}

impl Usage {
    fn touch(&self) {
        *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
    }

    fn idle_for(&self) -> Duration {
        self.last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .map_or(Duration::ZERO, |at| at.elapsed())
    }
}

impl Running {
    /// Stops the browser, waits for it, and removes its profile once its helper processes let go of the files. A
    /// lasting profile's browser is asked to close first, so it writes its cookies down (it does so only now and then:
    /// killed, it would lose the last sign-in); it is killed if it has not ended within a few seconds.
    ///
    /// The browser is always asked over its protocol: the process started may be a launcher that handed over to
    /// another one and ended (Edge with an update waiting), so killing it alone would leave the browser running.
    async fn stop(mut self) {
        let _ = timeout(Duration::from_secs(3), self.link.close_browser()).await;
        let Some(child) = self.child.as_mut() else { return };
        if !self.temporary && timeout(Duration::from_secs(5), child.wait()).await.is_ok() {
            return;
        }
        let _ = child.kill().await;
        if !self.temporary {
            return;
        }
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                return;
            }
            sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Dropped without `stop`: the browser is asked to close (when a runtime is there to ask it) and the process told
        // to end, and its profile is removed from a thread once the files are free (a few seconds at most; left in the
        // temporary folder if the program ends first).
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let link = self.link.clone();
            runtime.spawn(async move {
                let _ = timeout(Duration::from_secs(3), link.close_browser()).await;
            });
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
        let profile = std::mem::take(&mut self.profile);
        if !self.temporary || profile.as_os_str().is_empty() || !profile.exists() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("seshat-browser-cleanup".to_owned())
            .spawn(move || {
                for _ in 0..50 {
                    if std::fs::remove_dir_all(&profile).is_ok() || !profile.exists() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
    }
}

impl Browser {
    /// The browser at `executable` (of the Chromium family, or Firefox), headless, on a temporary profile. Nothing
    /// starts before the first page.
    #[must_use]
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self::made(executable.into(), None, false, None)
    }

    fn made(executable: PathBuf, profile: Option<PathBuf>, shown: bool, attached: Option<String>) -> Self {
        Self {
            inner: Arc::new(Inner {
                executable,
                launcher: Mutex::new(None),
                profile,
                attached,
                shown,
                running: tokio::sync::Mutex::new(None),
            }),
        }
    }

    /// The app's own browser (14.10d): the engine starts nothing and connects to `address`, the engine endpoint of the
    /// app's relay (`ws://127.0.0.1:<port>/<secret>/engine`). Every conversation gets a context of its own there, a session
    /// of the app's browser that nothing else shares; its tabs are the ones the person sees in the panel. Stopping it
    /// closes the connection, never the browser; a lost connection is made again with the next page.
    #[must_use]
    pub fn attach(address: impl Into<String>) -> Self {
        Self::made(PathBuf::from("the app's browser"), None, true, Some(address.into()))
    }

    /// Whether it is the app's own browser, which the engine does not start.
    #[must_use]
    pub fn is_attached(&self) -> bool {
        self.inner.attached.is_some()
    }

    /// Names the program that starts a browser of the Chromium family on two pipes, `<program> pipes <browser>
    /// <arguments>`, as the sandbox's sidecar does (23.8h): from its next start, the browser listens on no port.
    /// Windows needs one, since this crate cannot hand a browser its pipes there; without it the browser opens a
    /// `DevTools` port, which any program of the machine can drive. Elsewhere pipes are used without it. Firefox
    /// opens a port whatever is named: it serves the one session that holds it, and refuses the others.
    pub fn set_pipe_launcher(&self, program: Option<PathBuf>) {
        *self.launcher() = program;
    }

    fn launcher(&self) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
        self.inner
            .launcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The same browser, made again with these choices.
    fn again(&self, profile: Option<PathBuf>, shown: bool) -> Self {
        let made = Self::made(
            self.inner.executable.clone(),
            profile,
            shown,
            self.inner.attached.clone(),
        );
        made.set_pipe_launcher(self.launcher().clone());
        made
    }

    /// The same browser on a profile that lasts in `folder` (made if needed): its cookies and sign-ins stay from one
    /// start to the next, and the pages of every conversation share them (they open in the profile's own context
    /// instead of a private one each). Never point it at a person's own profile.
    #[must_use]
    pub fn with_profile(self, folder: impl Into<PathBuf>) -> Self {
        self.again(Some(folder.into()), self.inner.shown)
    }

    /// The same browser in a window the person sees, instead of headless.
    #[must_use]
    pub fn shown(self) -> Self {
        self.again(self.inner.profile.clone(), true)
    }

    /// Whether it runs in a window the person sees.
    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.inner.shown
    }

    /// Whether its profile lasts (and its pages share one context).
    pub(crate) fn lasts(&self) -> bool {
        self.inner.profile.is_some()
    }

    /// The browser named by `SESHAT_BROWSER`, else the first browser of the Chromium family found where browsers
    /// install themselves (on Linux, on the `PATH`): Chrome, Edge, Brave, Vivaldi, Opera, Chromium. `None` when there
    /// is none.
    #[must_use]
    pub fn detect() -> Option<Self> {
        if let Some(path) = std::env::var_os("SESHAT_BROWSER").filter(|path| !path.is_empty()) {
            return Some(Self::new(path));
        }
        installed_browsers()
            .into_iter()
            .find(|browser| browser.drivable)
            .map(|browser| Self::new(browser.path))
    }

    /// The program it runs.
    #[must_use]
    pub fn executable(&self) -> &Path {
        &self.inner.executable
    }

    /// Stops the browser if it runs, waits for it and removes its profile: for a host that shuts down. A later page
    /// starts it again.
    pub async fn close(&self) {
        let running = self.inner.running.lock().await.take();
        if let Some(browser) = running {
            browser.stop().await;
        }
    }

    /// The connection to the running browser, started when there is none or the last one died, and a guard that keeps
    /// it running until it is dropped.
    pub(crate) async fn connection(&self) -> Result<(Link, Busy), String> {
        let mut running = self.inner.running.lock().await;
        if running.as_ref().is_some_and(|browser| browser.link.is_closed()) {
            *running = None;
        }
        if running.is_none() {
            let launcher = self.launcher().clone();
            let browser = if let Some(address) = &self.inner.attached {
                join(address).await?
            } else {
                launch(
                    &self.inner.executable,
                    launcher.as_deref(),
                    self.inner.profile.as_deref(),
                    self.inner.shown,
                )
                .await?
            };
            spawn_reaper(Arc::downgrade(&self.inner), Arc::clone(&browser.usage));
            *running = Some(browser);
        }
        let Some(browser) = running.as_ref() else {
            return Err("the browser could not be started".to_owned());
        };
        browser.usage.active.fetch_add(1, Ordering::SeqCst);
        Ok((browser.link.clone(), Busy(Arc::clone(&browser.usage))))
    }
}

/// Keeps the browser running while it lives (a page being rendered, a conversation with pages open).
pub(crate) struct Busy(Arc<Usage>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.touch();
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Stops the browser once it has had nothing to do for [`IDLE`], and ends with it or with the [`Browser`].
fn spawn_reaper(inner: Weak<Inner>, usage: Arc<Usage>) {
    usage.touch();
    tokio::spawn(async move {
        loop {
            sleep(Duration::from_secs(30)).await;
            let Some(inner) = inner.upgrade() else { return };
            let mut running = inner.running.lock().await;
            let Some(browser) = running.as_ref() else { return };
            if !Arc::ptr_eq(&browser.usage, &usage) {
                return; // Another browser took its place.
            }
            if usage.active.load(Ordering::SeqCst) == 0 && usage.idle_for() >= IDLE {
                if let Some(browser) = running.take() {
                    drop(running);
                    browser.stop().await;
                }
                return;
            }
        }
    });
}

/// A browser found on the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstalledBrowser {
    /// Its id in the settings: `chrome`, `edge`, `brave`, `vivaldi`, `opera`, `chromium`, `firefox`.
    pub id: &'static str,
    /// Its name for a person.
    pub name: &'static str,
    /// Its program.
    pub path: PathBuf,
    /// Whether it can be driven: every browser known here can (the Chromium family over `DevTools`, Firefox over
    /// `WebDriver BiDi`); kept for a browser listed before its driver comes.
    pub drivable: bool,
}

/// A browser this crate knows: id, name, where it installs on Windows (under Program Files, Program Files (x86) or
/// the local application data), its app and program on macOS, its programs on Linux, whether it can be driven.
struct Known {
    id: &'static str,
    name: &'static str,
    windows: &'static str,
    mac: (&'static str, &'static str),
    linux: &'static [&'static str],
    drivable: bool,
}

const KNOWN: [Known; 7] = [
    Known {
        id: "chrome",
        name: "Google Chrome",
        windows: r"Google\Chrome\Application\chrome.exe",
        mac: ("Google Chrome", "Google Chrome"),
        linux: &["google-chrome", "google-chrome-stable"],
        drivable: true,
    },
    Known {
        id: "edge",
        name: "Microsoft Edge",
        windows: r"Microsoft\Edge\Application\msedge.exe",
        mac: ("Microsoft Edge", "Microsoft Edge"),
        linux: &["microsoft-edge", "microsoft-edge-stable"],
        drivable: true,
    },
    Known {
        id: "brave",
        name: "Brave",
        windows: r"BraveSoftware\Brave-Browser\Application\brave.exe",
        mac: ("Brave Browser", "Brave Browser"),
        linux: &["brave-browser", "brave"],
        drivable: true,
    },
    Known {
        id: "vivaldi",
        name: "Vivaldi",
        windows: r"Vivaldi\Application\vivaldi.exe",
        mac: ("Vivaldi", "Vivaldi"),
        linux: &["vivaldi", "vivaldi-stable"],
        drivable: true,
    },
    Known {
        id: "opera",
        name: "Opera",
        windows: r"Programs\Opera\opera.exe",
        mac: ("Opera", "Opera"),
        linux: &["opera"],
        drivable: true,
    },
    Known {
        id: "chromium",
        name: "Chromium",
        windows: r"Chromium\Application\chrome.exe",
        mac: ("Chromium", "Chromium"),
        linux: &["chromium", "chromium-browser"],
        drivable: true,
    },
    Known {
        id: "firefox",
        name: "Firefox",
        windows: r"Mozilla Firefox\firefox.exe",
        mac: ("Firefox", "firefox"),
        linux: &["firefox"],
        drivable: true,
    },
];

/// The browsers installed on the machine, each once, in the order above (Chromium family first, Firefox last).
#[must_use]
pub fn installed_browsers() -> Vec<InstalledBrowser> {
    KNOWN
        .iter()
        .filter_map(|known| {
            let path = places(known).into_iter().find(|path| path.is_file())?;
            Some(InstalledBrowser {
                id: known.id,
                name: known.name,
                path,
                drivable: known.drivable,
            })
        })
        .collect()
}

/// Where a known browser may be.
fn places(known: &Known) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if cfg!(windows) {
        for base in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(base) = std::env::var_os(base) {
                found.push(PathBuf::from(base).join(known.windows));
            }
        }
    } else if cfg!(target_os = "macos") {
        let (app, program) = known.mac;
        found.push(PathBuf::from(format!(
            "/Applications/{app}.app/Contents/MacOS/{program}"
        )));
    } else {
        let dirs = linux_dirs(std::env::var_os("PATH").as_deref());
        for name in known.linux {
            found.extend(dirs.iter().map(|dir| dir.join(name)));
        }
    }
    found
}

/// The folders a program is looked for on Linux: the `PATH`, then Snap's, which a program started from the desktop
/// often does not have on its `PATH` (`/snap/bin` is where Ubuntu's Chromium and Firefox are). Flatpak's browsers run in
/// their own sandbox and are not looked for: name one with `SESHAT_BROWSER`.
#[cfg_attr(not(unix), allow(dead_code))]
fn linux_dirs(path: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|path| std::env::split_paths(path).collect())
        .unwrap_or_default();
    let snap = PathBuf::from("/snap/bin");
    if !dirs.contains(&snap) {
        dirs.push(snap);
    }
    dirs
}

#[cfg(test)]
mod linux_tests {
    use std::path::PathBuf;

    use super::linux_dirs;

    #[test]
    fn snaps_folder_is_searched_once_after_the_path() {
        let path = std::env::join_paths(["/usr/bin", "/opt/bin"]).unwrap();
        let dirs = linux_dirs(Some(&path));
        assert_eq!(dirs, [PathBuf::from("/usr/bin"), "/opt/bin".into(), "/snap/bin".into()]);
        let with = std::env::join_paths(["/snap/bin", "/usr/bin"]).unwrap();
        assert_eq!(linux_dirs(Some(&with)).len(), 2);
        assert_eq!(linux_dirs(None), [PathBuf::from("/snap/bin")]);
    }
}

/// Whether the program is Firefox (driven over `WebDriver BiDi`; the others over `DevTools`).
fn is_firefox(executable: &Path) -> bool {
    executable
        .file_stem()
        .is_some_and(|stem| stem.to_string_lossy().to_ascii_lowercase().contains("firefox"))
}

/// The profile a browser starts on: the lasting one, or a new temporary one; and whether it is temporary.
fn profile_of(lasting: Option<&Path>) -> Result<(PathBuf, bool), String> {
    let profile = lasting.map_or_else(
        || {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            std::env::temp_dir().join(format!("seshat-browser-{}-{stamp}", std::process::id()))
        },
        Path::to_path_buf,
    );
    std::fs::create_dir_all(&profile).map_err(|error| format!("the browser's profile could not be made: {error}"))?;
    Ok((profile, lasting.is_none()))
}

/// Firefox's preferences, written in its profile before each start: like `--proxy-server` and
/// `--host-resolver-rules` for Chrome, a proxy that is not there, so nothing the host does not answer can leave
/// (loopback included); and none of its own calls home (telemetry, updates, captive portal, Safe Browsing, first-run
/// pages), nor password prompts.
const FIREFOX_PREFS: &str = r#"user_pref("network.proxy.type", 1);
user_pref("network.proxy.http", "127.0.0.1");
user_pref("network.proxy.http_port", 9);
user_pref("network.proxy.ssl", "127.0.0.1");
user_pref("network.proxy.ssl_port", 9);
user_pref("network.proxy.socks", "127.0.0.1");
user_pref("network.proxy.socks_port", 9);
user_pref("network.proxy.socks_remote_dns", true);
user_pref("network.proxy.no_proxies_on", "");
user_pref("network.proxy.allow_hijacking_localhost", true);
user_pref("network.dns.disablePrefetch", true);
user_pref("network.prefetch-next", false);
user_pref("network.http.speculative-parallel-limit", 0);
user_pref("network.captive-portal-service.enabled", false);
user_pref("network.connectivity-service.enabled", false);
user_pref("toolkit.telemetry.enabled", false);
user_pref("toolkit.telemetry.unified", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("app.update.auto", false);
user_pref("app.update.enabled", false);
user_pref("extensions.update.enabled", false);
user_pref("browser.safebrowsing.malware.enabled", false);
user_pref("browser.safebrowsing.phishing.enabled", false);
user_pref("browser.safebrowsing.downloads.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.startup.page", 0);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("datareporting.policy.firstRunURL", "");
user_pref("browser.newtabpage.enabled", false);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("signon.rememberSignons", false);
"#;

/// How a browser of the Chromium family is spoken to.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// Over pipes the shell hands it (Unix).
    #[cfg(unix)]
    Shell,
    /// Over pipes the named program hands it (Windows).
    #[cfg(not(unix))]
    Launcher(PathBuf),
    /// Over a `DevTools` port (Windows with no launcher).
    #[cfg(not(unix))]
    Port,
}

impl Way {
    #[cfg(unix)]
    fn of(_launcher: Option<&Path>) -> Self {
        Self::Shell
    }

    #[cfg(not(unix))]
    fn of(launcher: Option<&Path>) -> Self {
        launcher.map_or(Self::Port, |program| Self::Launcher(program.to_path_buf()))
    }

    fn pipes(&self) -> bool {
        match self {
            #[cfg(unix)]
            Self::Shell => true,
            #[cfg(not(unix))]
            Self::Launcher(_) => true,
            #[cfg(not(unix))]
            Self::Port => false,
        }
    }

    /// The command that starts `executable` this way, before the browser's own arguments.
    fn command(&self, executable: &Path) -> std::process::Command {
        match self {
            // The two pipes are the shell's standard input and output: it gives them the numbers the browser reads and
            // writes, 3 and 4, and becomes the browser.
            #[cfg(unix)]
            Self::Shell => {
                let mut command = seshat_tools_process::process::guarded("/bin/sh");
                command
                    .args(["-c", r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null"#, "sh"])
                    .arg(executable);
                command
            }
            #[cfg(not(unix))]
            Self::Launcher(program) => {
                let mut command = seshat_tools_process::process::guarded(program);
                command.arg("pipes").arg(executable);
                command
            }
            #[cfg(not(unix))]
            Self::Port => seshat_tools_process::process::guarded(executable),
        }
    }
}

/// The most lines of a browser's errors kept to say why it did not answer.
const SAID: usize = 5;

/// The flags the operator asked for through `SESHAT_BROWSER_FLAGS`, as words separated by spaces: how a container or a
/// CI run passes what a sandbox needs (`--no-sandbox`, `--disable-dev-shm-usage`), which the engine cannot know. Not a
/// tool's: a page cannot ask for one.
fn flags_of(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// Starts the browser, headless or in a window, on its lasting profile or a temporary one, and connects to it.
async fn launch(
    executable: &Path,
    launcher: Option<&Path>,
    lasting: Option<&Path>,
    shown: bool,
) -> Result<Running, String> {
    let asked = flags_of(&std::env::var("SESHAT_BROWSER_FLAGS").unwrap_or_default());
    if is_firefox(executable) {
        return launch_firefox(executable, lasting, shown, &asked).await;
    }
    let way = Way::of(launcher);
    let (profile, temporary) = profile_of(lasting)?;
    // The browser writes its port there once it listens; one left by an earlier run would name a port long gone.
    let port_file = profile.join("DevToolsActivePort");
    let _ = std::fs::remove_file(&port_file);
    let not_started =
        |error: std::io::Error| format!("the browser `{}` could not be started: {error}", executable.display());
    // On Unix a shell starts the browser: a path that is not there is said as such, not as a shell that ends.
    #[cfg(unix)]
    if executable.components().count() > 1 && !executable.is_file() {
        return Err(not_started(std::io::ErrorKind::NotFound.into()));
    }
    let mut command = Command::from(way.command(executable));
    if !shown {
        command.args(["--headless=new", "--disable-gpu"]);
    }
    // The operator's flags come before the ones below, and those below are what the engine's contract rests on (every
    // request answered through the egress client): a flag given later would overrule them.
    command.args(&asked);
    command.arg(if way.pipes() {
        "--remote-debugging-pipe"
    } else {
        "--remote-debugging-port=0"
    });
    command
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-default-apps",
            "--disable-sync",
            "--disable-domain-reliability",
            "--hide-crash-restore-bubble",
            "--mute-audio",
            // Every request is answered through the egress client. What is not paused (a WebSocket, a prefetch) finds no
            // address for a name, and goes to a proxy that is not there for an address, loopback included.
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--proxy-server=http://127.0.0.1:9",
            "--proxy-bypass-list=<-loopback>",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("about:blank")
        .stdin(if way.pipes() { Stdio::piped() } else { Stdio::null() })
        .stdout(if way.pipes() { Stdio::piped() } else { Stdio::null() })
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(not_started)?;
    let Some(stderr) = child.stderr.take() else {
        return Err("the browser's output could not be read".to_owned());
    };
    let connected = if way.pipes() {
        over_pipes(&mut child, stderr).await
    } else {
        over_port(stderr, &port_file).await
    };
    match connected {
        Ok(cdp) => Ok(Running {
            link: Link::Cdp(cdp),
            child: Some(child),
            profile,
            temporary,
            usage: Arc::default(),
        }),
        Err(why) => {
            let _ = child.start_kill();
            if temporary {
                let _ = std::fs::remove_dir_all(&profile);
                return Err(format!("the browser `{}` {why}", executable.display()));
            }
            Err(format!(
                "the browser `{}` {why} (is it already open on its Seshat profile, {}?)",
                executable.display(),
                profile.display()
            ))
        }
    }
}

/// The connection to the app's browser at `address`: nothing is started, and nothing of it is removed when it ends.
async fn join(address: &str) -> Result<Running, String> {
    let cdp = Cdp::connect(address).await.map_err(|why| {
        format!("the app's browser could not be reached: {why} (is Seshat Studio running, with its browser?)")
    })?;
    cdp.mark_app();
    Ok(Running {
        link: Link::Cdp(cdp),
        child: None,
        profile: PathBuf::new(),
        temporary: false,
        usage: Arc::default(),
    })
}

/// The connection over the pipes of a browser just started, once it answers.
async fn over_pipes(child: &mut Child, stderr: ChildStderr) -> Result<Cdp, String> {
    let (Some(commands), Some(answers)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("has no pipes".to_owned());
    };
    // Its errors are read to the end, so a full pipe never stops it; the last ones say why it does not answer.
    let said = Arc::new(Mutex::new(VecDeque::new()));
    let kept = Arc::clone(&said);
    let reading = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut said = kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if said.len() == SAID {
                said.pop_front();
            }
            said.push_back(line);
        }
    });
    let cdp = Cdp::over_pipes(answers, commands);
    if matches!(
        timeout(START, cdp.call("Browser.getVersion", json!({}), None)).await,
        Ok(Ok(_))
    ) {
        return Ok(cdp);
    }
    let _ = timeout(Duration::from_millis(500), reading).await;
    let said = said.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    Err(if said.is_empty() {
        "did not answer over its pipes".to_owned()
    } else {
        format!("did not answer over its pipes: {}", said.join(" / "))
    })
}

/// The connection to the `DevTools` port of a browser just started. The address comes as a line on standard error, or
/// in the profile's port file: a launcher that hands over to another process (Edge with an update waiting) ends at once
/// and writes nothing, while the browser writes the file.
async fn over_port(stderr: ChildStderr, port_file: &Path) -> Result<Cdp, String> {
    let mut lines = BufReader::new(stderr).lines();
    let address = timeout(START, async {
        let mut reading = true;
        loop {
            tokio::select! {
                line = lines.next_line(), if reading => match line {
                    Ok(Some(line)) => {
                        if let Some(address) = line.trim().strip_prefix("DevTools listening on ") {
                            return address.to_owned();
                        }
                    }
                    _ => reading = false,
                },
                () = sleep(Duration::from_millis(100)) => {
                    if let Some(address) = std::fs::read_to_string(port_file).ok().as_deref().and_then(port_address) {
                        return address;
                    }
                }
            }
        }
    })
    .await
    .map_err(|_| "did not open its DevTools port".to_owned())?;
    // Its output is read to the end, so a full pipe never stops it.
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    Cdp::connect(&address).await
}

/// Starts Firefox on its profile (its preferences written first) and connects to it over `WebDriver BiDi`. Its
/// address is read from the profile (`WebDriverBiDiServer.json`): the line it writes on standard error does not
/// reach a pipe on Windows.
async fn launch_firefox(
    executable: &Path,
    lasting: Option<&Path>,
    shown: bool,
    asked: &[String],
) -> Result<Running, String> {
    let (profile, temporary) = profile_of(lasting)?;
    std::fs::write(profile.join("user.js"), FIREFOX_PREFS)
        .map_err(|error| format!("the browser's preferences could not be written: {error}"))?;
    let port_file = profile.join("WebDriverBiDiServer.json");
    let _ = std::fs::remove_file(&port_file);
    let mut command = Command::from(seshat_tools_process::process::guarded(executable));
    if !shown {
        command.arg("--headless");
    }
    command.args(asked);
    let mut child = command
        .args(["--remote-debugging-port", "0", "--no-remote", "--profile"])
        .arg(&profile)
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("the browser `{}` could not be started: {error}", executable.display()))?;
    let address = timeout(START, async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&port_file)
                && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                && let Some(port) = value["ws_port"].as_u64().filter(|port| *port > 0)
            {
                return format!("ws://127.0.0.1:{port}");
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let Ok(address) = address else {
        let _ = child.start_kill();
        if temporary {
            let _ = std::fs::remove_dir_all(&profile);
        }
        return Err(format!(
            "the browser `{}` did not open its WebDriver BiDi port (is it already open on this profile?)",
            executable.display()
        ));
    };
    let bidi = bidi::Bidi::connect(&address).await?;
    Ok(Running {
        link: Link::Bidi(bidi),
        child: Some(child),
        profile,
        temporary,
        usage: Arc::default(),
    })
}

/// The `DevTools` address in a `DevToolsActivePort` file: its port on the first line, the browser's path on the second.
/// `None` while the file is not whole yet.
fn port_address(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    let port: u16 = lines.next()?.parse().ok()?;
    let path = lines.next().filter(|path| path.starts_with("/devtools/browser/"))?;
    (port != 0).then(|| format!("ws://127.0.0.1:{port}{path}"))
}

#[cfg(test)]
mod tests {
    use super::{KNOWN, port_address};

    #[test]
    fn the_flags_the_operator_asks_for_are_read_as_words() {
        let flags = super::flags_of("  --no-sandbox\n--disable-dev-shm-usage\t--lang=fr  ");
        assert_eq!(
            flags.iter().map(String::as_str).collect::<Vec<_>>(),
            ["--no-sandbox", "--disable-dev-shm-usage", "--lang=fr"],
            "what a container or a CI run passes, and nothing else"
        );
        assert!(
            super::flags_of("").is_empty(),
            "nothing asked starts the browser as before"
        );
        assert!(super::flags_of("  \n\t ").is_empty());
    }

    #[test]
    fn the_port_file_gives_the_address_once_whole() {
        assert_eq!(
            port_address("63074\n/devtools/browser/68afc8dc-4c6d\n").as_deref(),
            Some("ws://127.0.0.1:63074/devtools/browser/68afc8dc-4c6d")
        );
        assert_eq!(
            port_address("63074\r\n/devtools/browser/abc").as_deref(),
            Some("ws://127.0.0.1:63074/devtools/browser/abc")
        );
        assert_eq!(port_address(""), None);
        assert_eq!(port_address("63074\n"), None, "the path is not written yet");
        assert_eq!(port_address("630"), None);
        assert_eq!(port_address("0\n/devtools/browser/abc"), None);
        assert_eq!(port_address("port\n/devtools/browser/abc"), None);
    }

    /// A script standing for a browser: it answers the first command it reads on descriptor 3 by descriptor 4.
    #[cfg(unix)]
    #[tokio::test]
    async fn on_unix_a_browser_is_given_its_pipes_as_descriptors_3_and_4_and_no_port() {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = std::env::temp_dir().join(format!("seshat-fake-browser-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let script = folder.join("browser");
        std::fs::write(
            &script,
            "#!/bin/bash\n\
             IFS= read -r -d '' command <&3\n\
             printf 'printed on standard output\\n'\n\
             printf '{\"id\":1,\"result\":{\"arguments\":\"%s\"}}\\0' \"$*\" >&4\n\
             IFS= read -r -d '' command <&3\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let browser = super::Browser::new(&script);
        let (link, _busy) = browser.connection().await.expect("it answers over its pipes");
        assert!(!link.is_closed());
        browser.close().await;
        // A script that says why it does not answer.
        std::fs::write(&script, "#!/bin/bash\necho 'no display here' >&2\n").unwrap();
        let why = super::Browser::new(&script).connection().await.map(|_| ()).unwrap_err();
        assert!(why.contains("no display here"), "{why}");
        let missing = super::Browser::new(folder.join("missing"))
            .connection()
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(missing.contains("could not be started"), "{missing}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn each_known_browser_is_listed_once_and_each_is_driven_by_its_protocol() {
        let mut ids: Vec<&str> = KNOWN.iter().map(|known| known.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), KNOWN.len());
        assert!(
            KNOWN.iter().all(|known| known.drivable),
            "Firefox too, over WebDriver BiDi"
        );
        assert_eq!(KNOWN[0].id, "chrome", "the first found is the default, as before");
        assert!(super::is_firefox(std::path::Path::new(
            r"C:\Program Files\Mozilla Firefox\firefox.exe"
        )));
        assert!(super::is_firefox(std::path::Path::new("/usr/bin/firefox-esr")));
        assert!(!super::is_firefox(std::path::Path::new("/usr/bin/google-chrome")));
    }
}
