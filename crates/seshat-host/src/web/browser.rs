//! The browser the agent drives (14.10b1): the internal one (headless; the Studio panel will show it), or a browser
//! installed on the machine, in a window the person watches, on a profile of its own that lasts. `web_fetch` always
//! reads in the internal one. The network preset and the downloads folder are what a conversation starts with (14.10b2).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use seshat_core_types::{Error, ErrorKind};
use seshat_web_browser::{Browser, BrowserSessions, InstalledBrowser, NetworkPreset};

use crate::host::Host;

/// The choice of the internal browser.
pub const INTERNAL_BROWSER: &str = "internal";
/// The settings key.
const KEY: &str = "browser";

/// The agent's browser is chosen by what is installed: Playwright's when its server runs, Seshat's own otherwise.
pub const AGENT_AUTO: &str = "auto";
/// The agent is given Seshat's own browser tools (`browser_*`).
pub const AGENT_SESHAT: &str = "seshat";
/// The agent is given the Playwright server's tools (`mcp__playwright__browser_*`).
pub const AGENT_PLAYWRIGHT: &str = "playwright";
/// The values of [`BrowserPrefs::agent`].
pub const AGENT_CHOICES: [&str; 3] = [AGENT_AUTO, AGENT_SESHAT, AGENT_PLAYWRIGHT];

/// Which of the two browsers a turn offers the agent: one only, never both (two sets of tools for the same job make a
/// model pick either). `preference` is [`BrowserPrefs::agent`], `playwright_live` whether the Playwright server is running
/// and `seshat_available` whether Seshat's own browser can run (the app's, or one found on the machine).
///
/// `auto` and `playwright` give Playwright's when it runs, Seshat's otherwise (a person who asked for Playwright and
/// has none running is not left with no browser: the settings say which one the agent has). `seshat` gives Seshat's, or
/// Playwright's when Seshat's cannot run at all and Playwright's can.
#[must_use]
pub fn agent_browser(preference: &str, playwright_live: bool, seshat_available: bool) -> &'static str {
    match preference {
        AGENT_SESHAT if seshat_available || !playwright_live => AGENT_SESHAT,
        AGENT_SESHAT => AGENT_PLAYWRIGHT,
        _ if playwright_live => AGENT_PLAYWRIGHT,
        _ => AGENT_SESHAT,
    }
}

/// Where the agent's browser runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BrowserPrefs {
    /// [`INTERNAL_BROWSER`], or the id of an installed browser (`chrome`, `edge`, `brave`...).
    #[serde(default = "internal")]
    pub choice: String,
    /// What a conversation's pages load when it starts: `default`, `text_only` or `aggressive` (its tools may
    /// change it afterwards).
    #[serde(default = "default_network")]
    pub network: String,
    /// Where the downloads go (a conversation's own folder under it, for the internal browser); none for
    /// `<data>/downloads`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<PathBuf>,
    /// The engine a lone word typed in the browser panel's address bar is looked up with ([`SEARCH_ENGINES`]).
    #[serde(default = "default_search")]
    pub search: String,
    /// Which browser the agent is given, one at a time ([`AGENT_CHOICES`], [`agent_browser`]).
    #[serde(default = "default_agent")]
    pub agent: String,
}

fn default_agent() -> String {
    AGENT_AUTO.to_owned()
}

/// The engines a lone word in the browser panel's address bar may be looked up with: its id, its name, and where its
/// query goes. The browser panel reads them with the settings, so the list lives here once.
pub const SEARCH_ENGINES: [(&str, &str, &str); 4] = [
    ("bing", "Bing", "https://www.bing.com/search?q="),
    ("google", "Google", "https://www.google.com/search?q="),
    ("brave", "Brave", "https://search.brave.com/search?q="),
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
];

/// The first engine, which is the one a lone word goes to until the person picks another. Bing, not Google: Google
/// answers the panel's browser with its captcha instead of results, whatever it is told about the browser (14.9d4i),
/// so the engines that do let it through come first and a search from the address bar works out of the box.
fn default_search() -> String {
    SEARCH_ENGINES[0].0.to_owned()
}

fn internal() -> String {
    INTERNAL_BROWSER.to_owned()
}

fn default_network() -> String {
    NetworkPreset::Default.name().to_owned()
}

impl Default for BrowserPrefs {
    fn default() -> Self {
        Self {
            choice: internal(),
            network: default_network(),
            downloads: None,
            search: default_search(),
            agent: default_agent(),
        }
    }
}

impl BrowserPrefs {
    /// The preset, `default` when the one kept is unknown.
    fn preset(&self) -> NetworkPreset {
        NetworkPreset::named(&self.network).unwrap_or_default()
    }
}

/// The browser settings of a host.
pub struct BrowserSettings<'a> {
    host: &'a Host,
}

impl BrowserSettings<'_> {
    /// The choice; the internal browser when none was made.
    ///
    /// # Errors
    ///
    /// When the settings cannot be read.
    pub fn prefs(&self) -> seshat_core_types::Result<BrowserPrefs> {
        Ok(self.host.settings.get(KEY)?.unwrap_or_default())
    }

    /// The browsers installed on the machine (Firefox among them, driven over `WebDriver BiDi` since 14.10c1).
    #[must_use]
    pub fn installed(&self) -> Vec<InstalledBrowser> {
        seshat_web_browser::installed_browsers()
    }

    /// Whether the internal browser can run (a browser of the Chromium family was found for it).
    #[must_use]
    pub fn internal_available(&self) -> bool {
        self.host.browser.is_some()
    }

    /// Chooses where the agent's browser runs; the browser running now is closed (its pages with it), and the next
    /// page starts the chosen one.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for a browser that is not installed or cannot be driven yet; when the settings
    /// cannot be written.
    pub fn choose(&self, choice: &str) -> seshat_core_types::Result<BrowserPrefs> {
        let choice = choice.trim();
        if choice != INTERNAL_BROWSER {
            let installed = self.installed();
            let Some(found) = installed.iter().find(|browser| browser.id == choice) else {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    format!("`{choice}` is not a browser installed here"),
                ));
            };
            if !found.drivable {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    format!("{} cannot be driven yet: choose another browser", found.name),
                ));
            }
        }
        let mut prefs = self.prefs()?;
        choice.clone_into(&mut prefs.choice);
        self.host.settings.set(KEY, &prefs)?;
        let old = self.host.browser_slot().take();
        if let Some((_, sessions)) = old {
            close_later(sessions.browser().clone());
        }
        Ok(prefs)
    }

    /// Sets what the pages of the conversations started from now on load (`default`, `text_only`, `aggressive`); the
    /// conversations already started keep their policy, and the browser keeps running.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for an unknown preset; when the settings cannot be read or written.
    pub fn set_network(&self, preset: &str) -> seshat_core_types::Result<BrowserPrefs> {
        let Some(found) = NetworkPreset::named(preset) else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "`{}` is not a network preset: `default`, `text_only` or `aggressive`",
                    preset.trim()
                ),
            ));
        };
        let mut prefs = self.prefs()?;
        found.name().clone_into(&mut prefs.network);
        self.host.settings.set(KEY, &prefs)?;
        if let Some(sessions) = self.host.current_browser_sessions() {
            sessions.set_network_preset(found);
        }
        Ok(prefs)
    }

    /// Sets where the downloads of the conversations started from now on go: an absolute folder (made when the first
    /// file comes), or none for `<data>/downloads`. The conversations already started keep their folder.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for a folder that is not absolute; when the settings cannot be read or written.
    pub fn set_downloads(&self, folder: Option<PathBuf>) -> seshat_core_types::Result<BrowserPrefs> {
        let folder = folder.filter(|folder| !folder.as_os_str().is_empty());
        if let Some(folder) = &folder
            && !folder.is_absolute()
        {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("the downloads folder must be a full path, not `{}`", folder.display()),
            ));
        }
        let mut prefs = self.prefs()?;
        prefs.downloads = folder;
        self.host.settings.set(KEY, &prefs)?;
        if let Some(sessions) = self.host.current_browser_sessions() {
            sessions.set_downloads(self.folder_of(&prefs));
        }
        Ok(prefs)
    }

    /// Sets the engine a lone word typed in the browser panel's address bar is looked up with.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for an engine that is not offered; when the settings cannot be read or written.
    pub fn set_search(&self, engine: &str) -> seshat_core_types::Result<BrowserPrefs> {
        let engine = engine.trim().to_lowercase();
        if !SEARCH_ENGINES.iter().any(|(id, _, _)| *id == engine) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("`{engine}` is not a search engine: bing, google, brave or duckduckgo"),
            ));
        }
        let mut prefs = self.prefs()?;
        engine.clone_into(&mut prefs.search);
        self.host.settings.set(KEY, &prefs)?;
        Ok(prefs)
    }

    /// Sets which browser the agent is given: `auto` (Playwright's when its server runs, Seshat's otherwise), `seshat` or
    /// `playwright`. Taken from the next turn.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for a value that is none of these; when the settings cannot be read or written.
    pub fn set_agent(&self, choice: &str) -> seshat_core_types::Result<BrowserPrefs> {
        let choice = choice.trim().to_lowercase();
        if !AGENT_CHOICES.contains(&choice.as_str()) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("`{choice}` is not a browser for the agent: auto, seshat or playwright"),
            ));
        }
        let mut prefs = self.prefs()?;
        prefs.agent = choice;
        self.host.settings.set(KEY, &prefs)?;
        Ok(prefs)
    }

    /// The browser the agent has now, `seshat` or `playwright`: what the choice comes to given what is running.
    #[must_use]
    pub fn agent_now(&self) -> &'static str {
        let prefs = self.prefs().unwrap_or_default();
        agent_browser(
            &prefs.agent,
            self.host.playwright_live(),
            self.host.browser_sessions().is_some(),
        )
    }

    /// The downloads folder in use: the one chosen, or `<data>/downloads`.
    #[must_use]
    pub fn downloads_folder(&self) -> PathBuf {
        self.prefs()
            .map_or_else(|_| self.host.data_dir.join("downloads"), |prefs| self.folder_of(&prefs))
    }

    fn folder_of(&self, prefs: &BrowserPrefs) -> PathBuf {
        prefs
            .downloads
            .clone()
            .unwrap_or_else(|| self.host.data_dir.join("downloads"))
    }
}

/// Closes a browser in the background (it may take a few seconds to write its cookies down).
fn close_later(browser: Browser) {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(async move { browser.close().await });
    }
}

impl Host {
    /// Whether the Playwright server is running (its tools are in the hub).
    pub(crate) fn playwright_live(&self) -> bool {
        self.mcp_hub
            .tools()
            .iter()
            .any(|(server, _)| server == crate::extensions::playwright::PLAYWRIGHT_SERVER)
    }

    /// The browser settings.
    #[must_use]
    pub fn browser_settings(&self) -> BrowserSettings<'_> {
        BrowserSettings { host: self }
    }

    pub(crate) fn browser_slot(&self) -> std::sync::MutexGuard<'_, Option<(String, BrowserSessions)>> {
        self.browser_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The conversations' browsers as the settings choose them now, made when the choice changed: the internal
    /// browser (none when no browser was found), or an installed one in a window on its lasting profile
    /// (`<data>/browser-profile/<id>`). A choice whose browser is gone falls back to the internal one.
    pub(crate) fn browser_sessions(&self) -> Option<BrowserSessions> {
        let settings = self.browser_settings();
        let prefs = settings.prefs().unwrap_or_default();
        // Inside the app, the agent drives the app's own browser (14.10d4), unless the person chose an installed browser
        // of their own in the settings: that explicit choice stays.
        let app = (prefs.choice == INTERNAL_BROWSER)
            .then_some(self.app_engine.as_deref())
            .flatten();
        let choice = if app.is_some() {
            format!("{INTERNAL_BROWSER}+app")
        } else {
            prefs.choice.clone()
        };
        let mut slot = self.browser_slot();
        if let Some((made_for, sessions)) = slot.as_ref()
            && *made_for == choice
        {
            self.on_pipes(sessions.browser());
            return Some(sessions.clone());
        }
        let installed = (app.is_none() && choice != INTERNAL_BROWSER)
            .then(seshat_web_browser::installed_browsers)
            .and_then(|all| all.into_iter().find(|browser| browser.id == choice && browser.drivable));
        let browser = match (app, installed) {
            (Some(address), _) => Browser::attach(address),
            (None, Some(found)) => Browser::new(found.path)
                .with_profile(self.data_dir.join("browser-profile").join(found.id))
                .shown(),
            (None, None) => self.browser.clone()?,
        };
        self.on_pipes(&browser);
        let http =
            seshat_core_egress::EgressClient::public_only(Arc::clone(&self.egress), Duration::from_secs(10)).ok()?;
        let sessions = BrowserSessions::new(browser, http).with_downloads(settings.folder_of(&prefs));
        sessions.set_network_preset(prefs.preset());
        if let Some((_, old)) = slot.replace((choice, sessions.clone())) {
            close_later(old.browser().clone());
        }
        Some(sessions)
    }

    /// Names to `browser` the program that starts it on pipes, so that it listens on no port, which a confined command
    /// could drive: the sandbox's sidecar, on the systems that need it (23.8h). Taken at its next start.
    pub(crate) fn on_pipes(&self, browser: &Browser) {
        let program = self
            .sandbox_settings()
            .ok()
            .and_then(|settings| settings.program)
            .filter(|program| program.is_file());
        browser.set_pipe_launcher(program);
    }

    /// The conversations' browsers if they are running, for a person to watch one and act in it
    /// ([`BrowserSessions::watch`], [`BrowserSessions::act`], keyed by the session id); never started for that.
    #[must_use]
    pub fn browsers(&self) -> Option<BrowserSessions> {
        self.current_browser_sessions()
    }

    /// The conversations' browsers, started if they are not running: for a link the person opens in a conversation
    /// (14.9f5a, [`PersonInput::Open`](seshat_web_browser::PersonInput::Open)). `None` when the host has no browser.
    #[must_use]
    pub fn browsers_started(&self) -> Option<BrowserSessions> {
        self.browser_sessions()
    }

    /// The conversations' browsers made so far, without making any.
    pub(crate) fn current_browser_sessions(&self) -> Option<BrowserSessions> {
        self.browser_slot().as_ref().map(|(_, sessions)| sessions.clone())
    }

    /// Closes the browsers the host started, waiting for them: for a host that shuts down (a browser in a window
    /// writes its cookies down as it closes).
    pub async fn close_browsers(&self) {
        let current = self.browser_slot().take();
        if let Some((_, sessions)) = current {
            sessions.browser().close().await;
        }
        if let Some(browser) = &self.browser {
            browser.close().await;
        }
    }
}
