//! MCP servers: the records a person keeps, their secret values, and the servers the host has started.
//!
//! A record holds the transport and the *names* of the environment variables (stdio) or headers (HTTP) the server
//! needs; their values are secrets and live in [`Secrets`] under `mcp:<id>`. [`Host::mcp_reload`](crate::Host) starts
//! the enabled servers and keeps them until the next reload: dropping a server ends its process, and
//! [`Host::close_mcp_servers`](crate::Host::close_mcp_servers) ends them all and waits.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use seshat_agent_mcp::http::HttpConfig;
use seshat_agent_mcp::stdio::StdioCommand;
use seshat_agent_mcp::{McpOptions, McpServer};
use seshat_agent_tools::Tool;
use seshat_core_egress::EgressPolicy;
use seshat_model_api::CancellationToken;

use crate::extensions::playwright::Driven;
use crate::store::secrets::Secrets;
use crate::store::settings::SettingsStore;
use crate::util::{invalid, safe_component, storage};

const MCP: &str = "mcp_servers";

/// What a secret value of a server reads as: a page shows that a value is kept without showing it, and a value sent
/// back as this keeps the one kept ([`Mcp::set_values`]).
pub const MCP_KEPT_VALUE: &str = "••••••••";

/// How a server is reached.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpTransport {
    /// A child process speaking on its standard input and output.
    Stdio {
        /// The program.
        command: String,
        /// Its arguments.
        #[serde(default)]
        args: Vec<String>,
    },
    /// A server reached over Streamable HTTP.
    Http {
        /// Its URL.
        url: String,
    },
}

/// One server as stored. Never holds a secret value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McpServerConfig {
    /// Its id, which prefixes the names of its tools (`mcp__<id>__<tool>`): letters, digits, `-` and `_`.
    pub id: String,
    /// A name to show.
    #[serde(default)]
    pub display_name: Option<String>,
    /// How it is reached.
    pub transport: McpTransport,
    /// The names of the environment variables (stdio) or headers (HTTP) whose values are kept as secrets.
    #[serde(default)]
    pub secret_names: Vec<String>,
    /// How long a call may take, in seconds (the engine's default when absent).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Whether [`Host::mcp_reload`](crate::Host) starts it.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Tools of this server, by their own names, that run without asking the person (33.9b). A deny rule, a danger and the
    /// read-only and plan modes still hold. Empty unless whoever set the server up listed some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
}

fn yes() -> bool {
    true
}

impl McpServerConfig {
    /// An enabled server with no secrets and the default timeout.
    #[must_use]
    pub fn new(id: impl Into<String>, transport: McpTransport) -> Self {
        Self {
            id: id.into(),
            display_name: None,
            transport,
            secret_names: Vec::new(),
            timeout_secs: None,
            enabled: true,
            allowed_tools: Vec::new(),
        }
    }
}

/// What starting a server came to.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpStatus {
    /// The server's id.
    pub id: String,
    /// Whether it started and listed its tools.
    pub ok: bool,
    /// Why not, when it did not.
    pub error: Option<String>,
    /// How many tools it offers.
    pub tools: usize,
}

/// The MCP records of a host.
#[derive(Clone, Copy)]
pub struct Mcp<'a> {
    settings: &'a SettingsStore,
    secrets: &'a dyn Secrets,
    /// The address of the browser the app holds, for the Playwright server.
    app_browser: Option<&'a str>,
    /// The host's data folder, where the engine the host set up is.
    data_dir: &'a std::path::Path,
}

impl std::fmt::Debug for Mcp<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mcp").finish_non_exhaustive()
    }
}

impl<'a> Mcp<'a> {
    pub(crate) fn new(settings: &'a SettingsStore, secrets: &'a dyn Secrets, data_dir: &'a std::path::Path) -> Self {
        Self {
            settings,
            secrets,
            app_browser: None,
            data_dir,
        }
    }

    pub(crate) fn with_app_browser(mut self, address: Option<&'a str>) -> Self {
        self.app_browser = address;
        self
    }

    /// Every server, in the order they were added.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn list(&self) -> seshat_core_types::Result<Vec<McpServerConfig>> {
        Ok(self.settings.get(MCP)?.unwrap_or_default())
    }

    /// The server `id`.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn get(&self, id: &str) -> seshat_core_types::Result<Option<McpServerConfig>> {
        Ok(self.list()?.into_iter().find(|s| s.id == id))
    }

    /// Adds a server, or replaces the one with the same id (its place and its secret values are kept).
    ///
    /// # Errors
    /// The id is not a plain id, the command or URL is empty, the URL is not `http(s)`, or the settings cannot be
    /// written.
    pub fn upsert(&self, config: McpServerConfig) -> seshat_core_types::Result<McpServerConfig> {
        safe_component(&config.id)?;
        match &config.transport {
            McpTransport::Stdio { command, .. } if command.trim().is_empty() => {
                return Err(invalid("a stdio server needs a command"));
            }
            McpTransport::Http { url } if !(url.starts_with("http://") || url.starts_with("https://")) => {
                return Err(invalid(format!("`{url}` is not an http(s) URL")));
            }
            _ => {}
        }
        let mut all = self.list()?;
        match all.iter_mut().find(|s| s.id == config.id) {
            Some(slot) => *slot = config.clone(),
            None => all.push(config.clone()),
        }
        self.settings.set(MCP, &all)?;
        Ok(config)
    }

    /// Deletes a server and its secret values; `false` when there was none.
    ///
    /// # Errors
    /// The settings or the secrets cannot be written.
    pub fn remove(&self, id: &str) -> seshat_core_types::Result<bool> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|s| s.id != id);
        if all.len() == before {
            return Ok(false);
        }
        self.settings.set(MCP, &all)?;
        self.secrets.delete(&secret_name(id))?;
        Ok(true)
    }

    /// Replaces the secret values of a server (environment variables or headers); the record keeps their names. A value
    /// of [`MCP_KEPT_VALUE`] keeps the value kept under that name (and drops the name when none is).
    ///
    /// # Errors
    /// There is no such server, or the settings or the secrets cannot be written.
    pub fn set_values(&self, id: &str, values: &BTreeMap<String, String>) -> seshat_core_types::Result<()> {
        let kept = self.values(id)?;
        let values: BTreeMap<String, String> = values
            .iter()
            .filter_map(|(name, value)| {
                if value == MCP_KEPT_VALUE {
                    kept.get(name).map(|kept| (name.clone(), kept.clone()))
                } else {
                    Some((name.clone(), value.clone()))
                }
            })
            .collect();
        let values = &values;
        let mut all = self.list()?;
        let slot = all
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| invalid(format!("there is no MCP server `{id}`")))?;
        slot.secret_names = values.keys().cloned().collect();
        if values.is_empty() {
            self.secrets.delete(&secret_name(id))?;
        } else {
            let text = serde_json::to_string(values).map_err(|e| storage("the values could not be encoded", e))?;
            self.secrets.set(&secret_name(id), &text)?;
        }
        self.settings.set(MCP, &all)
    }

    /// Reads a `{"mcpServers": {...}}` document (the shape other tools export) and adds each server it holds; secrets
    /// go to the secrets, never to the settings. Returns what was added or replaced.
    ///
    /// # Errors
    /// The text is not JSON or holds no server, or a server is not valid.
    pub fn import_json(&self, text: &str) -> seshat_core_types::Result<Vec<McpServerConfig>> {
        let root: Value = serde_json::from_str(text).map_err(|e| invalid(format!("not JSON: {e}")))?;
        // `mcpServers` (Claude's shape) or `servers` (Visual Studio Code's), else the servers themselves.
        let servers = root.get("mcpServers").or_else(|| root.get("servers")).unwrap_or(&root);
        let map = servers
            .as_object()
            .filter(|m| !m.is_empty())
            .ok_or_else(|| invalid("no MCP server found: expected {\"mcpServers\": {\"name\": {...}}}"))?;
        let mut added = Vec::new();
        for (name, def) in map {
            let id = clean_id(name);
            let strings = |key: &str| -> Vec<String> {
                def.get(key)
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default()
            };
            let pairs = |key: &str| -> BTreeMap<String, String> {
                def.get(key)
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let (transport, values) = if let Some(url) = def.get("url").and_then(Value::as_str) {
                (McpTransport::Http { url: url.to_owned() }, pairs("headers"))
            } else if let Some(command) = def.get("command").and_then(Value::as_str) {
                (
                    McpTransport::Stdio {
                        command: command.to_owned(),
                        args: strings("args"),
                    },
                    pairs("env"),
                )
            } else {
                return Err(invalid(format!("server `{name}` has neither a `command` nor a `url`")));
            };
            let mut config = McpServerConfig::new(id.clone(), transport);
            if id != *name {
                config.display_name = Some(name.clone());
            }
            self.upsert(config)?;
            self.set_values(&id, &values)?;
            if let Some(saved) = self.get(&id)? {
                added.push(saved);
            }
        }
        Ok(added)
    }

    fn values(&self, id: &str) -> seshat_core_types::Result<BTreeMap<String, String>> {
        match self.secrets.get(&secret_name(id))? {
            Some(text) => serde_json::from_str(&text).map_err(|e| storage("the stored values are not valid", e)),
            None => Ok(BTreeMap::new()),
        }
    }
}

pub(crate) fn secret_name(id: &str) -> String {
    format!("mcp:{id}")
}

/// A name as an id: characters outside letters, digits, `-` and `_` become `_`.
fn clean_id(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "server".to_owned()
    } else {
        cleaned
    }
}

/// One tool of a running server, for a page that lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpTool {
    /// The id of its server.
    pub server: String,
    /// Its name on the server (the model sees it as `mcp__<server>__<name>`).
    pub name: String,
    /// What it does.
    pub description: String,
}

/// How a server the host may serve itself (a connector served by an account) is to run now.
pub(crate) struct Managed {
    /// The id of the server, as a record would have it.
    pub(crate) id: String,
    pub(crate) plan: Plan,
}

pub(crate) enum Plan {
    /// As the record of that id says, when there is one: the host does not serve it.
    Record,
    /// Served by the host with this connection; its tools pass the guard of what an account serves.
    Account(HttpConfig),
    /// Not running, whatever a record says.
    Off,
}

/// The servers the host has started, and the tools they offer.
#[derive(Default)]
pub(crate) struct McpHub {
    state: Mutex<HubState>,
    /// Held while servers start, so that what is kept is what was asked last.
    changing: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct HubState {
    // Dropping a server ends its process: they live as long as the hub keeps them.
    servers: Vec<Arc<McpServer>>,
    tools: Vec<(String, Arc<dyn Tool>)>,
    status: Vec<McpStatus>,
}

fn lock(hub: &McpHub) -> MutexGuard<'_, HubState> {
    hub.state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The server a record describes, not started yet.
fn recorded(
    mcp: &Mcp<'_>,
    config: &McpServerConfig,
    egress: &Arc<EgressPolicy>,
) -> seshat_core_types::Result<Arc<McpServer>> {
    let values = mcp.values(&config.id)?;
    let mut options = McpOptions::default();
    if let Some(secs) = config.timeout_secs.filter(|s| *s > 0) {
        options = options.with_timeout(Duration::from_secs(secs));
    }
    Ok(match &config.transport {
        McpTransport::Http { url } => {
            let http = values
                .iter()
                .fold(HttpConfig::new(url), |http, (name, value)| http.header(name, value))
                .with_egress(Arc::clone(egress));
            McpServer::http(&config.id, http, options)
        }
        McpTransport::Stdio { command, args } => {
            let browser = (config.id == crate::PLAYWRIGHT_SERVER)
                .then(|| crate::extensions::playwright::driven(args, mcp.app_browser, mcp.settings, mcp.data_dir))
                .flatten();
            let files = crate::extensions::playwright::browser_files(mcp.data_dir);
            if browser.is_some() {
                // A server cannot start in a folder that is not there.
                std::fs::create_dir_all(&files).map_err(|error| {
                    seshat_core_types::Error::new(
                        seshat_core_types::ErrorKind::Unavailable,
                        format!("the browser's folder `{}` could not be made: {error}", files.display()),
                    )
                })?;
            }
            McpServer::stdio(
                &config.id,
                stdio_command(command, args, &values, browser.as_ref(), &files),
                options,
            )
        }
    })
}

/// How a server's program starts. `browser` is given for the Playwright server alone: which browser it drives, which
/// is of this run and not of the record. The address of an app's browser is a secret, which a command line would show
/// to every program of the person, and the settings would keep.
fn stdio_command(
    command: &str,
    args: &[String],
    values: &BTreeMap<String, String>,
    browser: Option<&Driven>,
    files: &std::path::Path,
) -> StdioCommand {
    // `npx` and the other scripts of the page's catalog are `.cmd` files on Windows.
    let program = crate::util::program_path(command);
    let args = browser.map_or_else(
        || args.to_vec(),
        |browser| crate::extensions::playwright::arguments(args, browser),
    );
    let command = args.into_iter().fold(StdioCommand::new(program), StdioCommand::arg);
    let command = values
        .iter()
        .fold(command, |command, (name, value)| command.env(name, value));
    // The host's browser server writes in the host's folder, never where the host was started, and gives whole paths.
    let command = match browser {
        Some(_) => command
            .working_dir(files)
            .env("PLAYWRIGHT_MCP_OUTPUT_DIR", files.to_string_lossy())
            .env("PLAYWRIGHT_MCP_FILE_PATHS", "absolute")
            .env(
                "PLAYWRIGHT_MCP_OUTPUT_MAX_SIZE",
                crate::extensions::playwright::FILES_AT_MOST.to_string(),
            ),
        None => command,
    };
    // Set last: the app's browser is the one to drive.
    match browser {
        Some(Driven::App(address)) => command.env(crate::extensions::playwright::ENDPOINT_VARIABLE, address),
        _ => command,
    }
}

impl HubState {
    /// Starts `server` and keeps it with its tools (those `guarded` lets through), or says why it did not start.
    async fn start(&mut self, id: &str, server: Arc<McpServer>, guarded: bool, cancel: &CancellationToken) {
        match server.tools(cancel).await {
            Ok(mut found) => {
                if guarded {
                    found = crate::github::guarded(found);
                }
                self.status.push(McpStatus {
                    id: id.to_owned(),
                    ok: true,
                    error: None,
                    tools: found.len(),
                });
                self.tools.extend(found.into_iter().map(|tool| (id.to_owned(), tool)));
                self.servers.push(server);
            }
            Err(error) => self.status.push(McpStatus {
                id: id.to_owned(),
                ok: false,
                error: Some(error.message().to_owned()),
                tools: 0,
            }),
        }
    }

    fn remove(&mut self, id: &str) {
        self.servers.retain(|server| server.name() != id);
        self.tools.retain(|(server, _)| server != id);
        self.status.retain(|status| status.id != id);
    }
}

impl McpHub {
    /// Stops what ran, starts every enabled server of `mcp` and those of `managed`, keeps those that answer.
    pub(crate) async fn reload(
        &self,
        mcp: &Mcp<'_>,
        egress: &Arc<EgressPolicy>,
        managed: Vec<Managed>,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<Vec<McpStatus>> {
        let _one = self.changing.lock().await;
        let mut next = HubState::default();
        let taken = |id: &str| managed.iter().any(|m| m.id == id && !matches!(m.plan, Plan::Record));
        for config in mcp.list()?.into_iter().filter(|c| c.enabled && !taken(&c.id)) {
            let server = recorded(mcp, &config, egress)?;
            if config.id == crate::PLAYWRIGHT_SERVER {
                self.release(&config.id).await;
            }
            next.start(&config.id, server, false, cancel).await;
        }
        for Managed { id, plan } in managed {
            if let Plan::Account(http) = plan {
                let server = McpServer::http(&id, http, McpOptions::default());
                next.start(&id, server, true, cancel).await;
            }
        }
        let status = next.status.clone();
        *lock(self) = next;
        Ok(status)
    }

    /// Stops and starts again the servers of `managed` only; the others run on.
    pub(crate) async fn refresh(
        &self,
        mcp: &Mcp<'_>,
        egress: &Arc<EgressPolicy>,
        managed: Vec<Managed>,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<()> {
        let _one = self.changing.lock().await;
        for Managed { id, plan } in managed {
            let mut started = HubState::default();
            match plan {
                Plan::Off => {}
                Plan::Account(http) => {
                    let server = McpServer::http(&id, http, McpOptions::default());
                    started.start(&id, server, true, cancel).await;
                }
                Plan::Record => {
                    if let Some(config) = mcp.list()?.into_iter().find(|c| c.id == id && c.enabled) {
                        let server = recorded(mcp, &config, egress)?;
                        started.start(&id, server, false, cancel).await;
                    }
                }
            }
            let mut state = lock(self);
            state.remove(&id);
            state.servers.append(&mut started.servers);
            state.tools.append(&mut started.tools);
            state.status.append(&mut started.status);
        }
        Ok(())
    }

    /// Ends the server `id` of the last reload, and waits, before the one that replaces it starts: the browser's server
    /// writes its profile down as it ends, and the next one's browser must find it written. One that a turn still uses
    /// is left to that turn, and ends with it.
    async fn release(&self, id: &str) {
        let held: Vec<Arc<McpServer>> = {
            let mut state = lock(self);
            let held = state.servers.iter().filter(|s| s.name() == id).cloned().collect();
            // Its tools go with it: each holds its server too.
            state.remove(id);
            held
        };
        let unused = held.into_iter().filter(|server| Arc::strong_count(server) == 1);
        end_all(unused.collect()).await;
    }

    /// Ends every started server, all at once, and waits: for a program that stops.
    pub(crate) async fn close(&self) {
        // A reload in progress is not waited for: what it is starting has nothing to write down yet.
        let ended = std::mem::take(&mut *lock(self));
        end_all(ended.servers).await;
    }

    /// Ends the server `id` and waits, for what removes its files.
    pub(crate) async fn end(&self, id: &str) {
        let _one = self.changing.lock().await;
        let ended = {
            let mut state = lock(self);
            let ended = state.servers.iter().filter(|s| s.name() == id).cloned().collect();
            state.remove(id);
            ended
        };
        end_all(ended).await;
    }

    /// The started server `id`, to call it for the host itself.
    pub(crate) fn server(&self, id: &str) -> Option<Arc<McpServer>> {
        lock(self).servers.iter().find(|server| server.name() == id).cloned()
    }

    /// The status of the last reload.
    pub(crate) fn status(&self) -> Vec<McpStatus> {
        lock(self).status.clone()
    }

    /// The tools of the started servers, each with the id of its server.
    pub(crate) fn tools(&self) -> Vec<(String, Arc<dyn Tool>)> {
        lock(self).tools.clone()
    }
}

/// Ends `servers` side by side, so that the wait is that of the slowest ([`McpServer::close`]).
async fn end_all(servers: Vec<Arc<McpServer>>) {
    let mut ending = tokio::task::JoinSet::new();
    for server in servers {
        ending.spawn(async move { server.close().await });
    }
    while ending.join_next().await.is_some() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded_before() -> Vec<String> {
        [
            "cli.js",
            "--cdp-endpoint",
            "http://127.0.0.1:50000",
            "--cdp-endpoint=http://127.0.0.1:50001",
            "--block-service-workers",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    #[test]
    fn the_address_of_the_apps_browser_is_in_the_environment_and_on_no_command_line() {
        let values = BTreeMap::from([("PLAYWRIGHT_MCP_CDP_ENDPOINT".to_owned(), "kept".to_owned())]);
        let secret = "http://127.0.0.1:1/secret-of-this-run";
        let app = Driven::App(secret.to_owned());
        let files = std::path::Path::new("files");
        let command = stdio_command("node", &recorded_before(), &values, Some(&app), files);
        written_in(&command, files);
        assert_eq!(command.args, ["cli.js", "--block-service-workers"]);
        // Set after the server's own values, so that it is the one read.
        assert_eq!(
            command.env.last(),
            Some(&("PLAYWRIGHT_MCP_CDP_ENDPOINT".to_owned(), secret.to_owned()))
        );
        // A server of the person's, with no browser to give it, is run as it is written.
        let command = stdio_command("node", &recorded_before(), &BTreeMap::new(), None, files);
        assert_eq!(command.args, recorded_before());
        assert!(command.env.is_empty() && command.working_dir.is_none());
    }

    /// The server starts in `files`, writes there, gives whole paths and keeps a bounded amount.
    fn written_in(command: &StdioCommand, files: &std::path::Path) {
        assert_eq!(command.working_dir.as_deref(), Some(files));
        for (name, value) in [
            ("PLAYWRIGHT_MCP_OUTPUT_DIR", files.to_str().unwrap()),
            ("PLAYWRIGHT_MCP_FILE_PATHS", "absolute"),
            ("PLAYWRIGHT_MCP_OUTPUT_MAX_SIZE", "209715200"),
        ] {
            let set: Vec<&str> = command
                .env
                .iter()
                .filter(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
                .collect();
            assert_eq!(set, [value], "{name}");
        }
    }

    #[test]
    fn a_browser_the_server_starts_itself_is_named_and_none_is_attached_to() {
        let own = Driven::Own {
            executable: Some("browser".into()),
            profile: "profile".into(),
            headed: false,
        };
        let files = std::path::Path::new("files");
        let command = stdio_command("node", &recorded_before(), &BTreeMap::new(), Some(&own), files);
        written_in(&command, files);
        let expected = [
            "cli.js",
            "--block-service-workers",
            "--user-data-dir",
            "profile",
            "--executable-path",
            "browser",
            "--headless",
        ];
        assert_eq!(command.args, expected);
        assert!(
            command
                .env
                .iter()
                .all(|(name, _)| name != "PLAYWRIGHT_MCP_CDP_ENDPOINT"),
            "no address: {:?}",
            command.env
        );

        let dir = tempfile::tempdir().unwrap();
        let settings = SettingsStore::new(dir.path().join("settings.json"));
        let engine = dir.path().join("engines").join("playwright").join("cli.js");
        let of = |program: &std::path::Path, app: Option<&str>| {
            let args = vec![program.to_string_lossy().into_owned()];
            crate::extensions::playwright::driven(&args, app, &settings, dir.path())
        };
        // The host's engine starts a browser on the host's profile, shown unless chosen otherwise.
        assert!(matches!(
            of(&engine, None),
            Some(Driven::Own { headed: true, profile, .. }) if profile == dir.path().join("browser").join("profile")
        ));
        assert_eq!(of(&engine, Some("a")), Some(Driven::App("a".to_owned())));
        assert_eq!(of(std::path::Path::new("their-own-server.js"), None), None);
    }
}
