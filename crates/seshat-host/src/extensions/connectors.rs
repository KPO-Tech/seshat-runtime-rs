//! Connectors (14.10e2): a vendor's hosted MCP server (GitHub, Linear...), reached over Streamable HTTP with the
//! person's own key as a bearer token. Written from what `SeshatOS`'s backend did (no code copied).
//!
//! A connector is an MCP server of the host named `connector-<kind>`, its `Authorization` header kept as a secret: the
//! MCP machinery starts it, loads its tools and says why it failed. The list of connectors is the app's (a product
//! choice): it gives it with [`Host::with_connectors`]. The MCP servers the person adds themselves never show the
//! connectors among them.

use std::collections::BTreeMap;

use serde::Serialize;
use seshat_model_api::CancellationToken;

use crate::extensions::mcp::{McpServerConfig, McpTransport};
use crate::github::GitHubAgentAccess;
use crate::host::Host;
use crate::util::invalid;

/// The prefix of a connector's MCP server: what tells it apart from the servers the person adds.
pub const CONNECTOR_PREFIX: &str = "connector-";

/// A connector the app offers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectorEntry {
    /// Its short name (`github`): letters, digits and `-`.
    pub kind: String,
    /// Its name as the vendor writes it.
    pub label: String,
    /// What the agent can do with it.
    pub description: String,
    /// How the page groups it (`productivity`, `payments`).
    pub category: String,
    /// The key's name as the vendor writes it (`Personal access token`).
    pub credential_label: String,
    /// Where the person makes the key.
    pub credential_url: Option<String>,
    /// The vendor's page about its MCP server.
    pub docs_url: Option<String>,
    /// The vendor's hosted MCP endpoint (Streamable HTTP, HTTPS).
    pub mcp_url: String,
    /// Whether the connected GitHub account serves it, in place of a key typed for it.
    github_account: bool,
}

impl ConnectorEntry {
    /// A connector: its short name, its name, what it does, its group, the key's name, the vendor's MCP address.
    #[must_use]
    pub fn new(
        kind: impl Into<String>,
        label: impl Into<String>,
        description: impl Into<String>,
        category: impl Into<String>,
        credential_label: impl Into<String>,
        mcp_url: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            label: label.into(),
            description: description.into(),
            category: category.into(),
            credential_label: credential_label.into(),
            credential_url: None,
            docs_url: None,
            mcp_url: mcp_url.into(),
            github_account: false,
        }
    }

    /// The connected GitHub account serves this connector: its endpoint is given the account's token, read only or not
    /// at all as [`GitHubAgentAccess`](crate::GitHubAgentAccess) says, and no key is typed for it. Only for GitHub's
    /// own endpoint.
    #[must_use]
    pub fn github_account(mut self) -> Self {
        self.github_account = true;
        self
    }

    pub(crate) fn uses_github_account(&self) -> bool {
        self.github_account
    }

    /// Where the person makes the key.
    #[must_use]
    pub fn credential_url(mut self, url: impl Into<String>) -> Self {
        self.credential_url = Some(url.into());
        self
    }

    /// The vendor's page about its MCP server.
    #[must_use]
    pub fn docs_url(mut self, url: impl Into<String>) -> Self {
        self.docs_url = Some(url.into());
        self
    }

    pub(crate) fn server_id(&self) -> String {
        format!("{CONNECTOR_PREFIX}{}", self.kind)
    }
}

/// One tool a connector gives the agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ConnectorTool {
    /// Its name on the vendor's server.
    pub name: String,
    /// What it does.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// A connector and where it stands, in the page's shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ConnectorState {
    /// Its short name.
    pub kind: String,
    /// Its name.
    pub label: String,
    /// What it does.
    pub description: String,
    /// Its group.
    pub category: String,
    /// The key's name.
    pub credential_label: String,
    /// Where to make the key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_url: Option<String>,
    /// The vendor's page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    /// `connected` (its tools are there), `error` (a key is kept and the server failed: see `last_error`), or
    /// `disconnected`.
    pub status: &'static str,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The tools it gives the agent.
    pub tools: Vec<ConnectorTool>,
    /// Whether the connected account serves it: it then takes no key.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub account: bool,
    /// Whether a key typed before is still kept while the account serves it, unused.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unused_key: bool,
}

/// The connectors of a host.
#[derive(Clone, Copy)]
pub struct Connectors<'a> {
    host: &'a Host,
}

impl std::fmt::Debug for Connectors<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connectors").finish_non_exhaustive()
    }
}

impl Host {
    /// The connectors the app offers, and where each stands.
    #[must_use]
    pub fn connectors(&self) -> Connectors<'_> {
        Connectors { host: self }
    }

    /// The connectors the app offers (its own choice).
    #[must_use]
    pub fn with_connectors(mut self, entries: Vec<ConnectorEntry>) -> Self {
        self.connectors = entries;
        self
    }
}

impl<'a> Connectors<'a> {
    fn entry(self, kind: &str) -> seshat_core_types::Result<&'a ConnectorEntry> {
        self.host
            .connectors
            .iter()
            .find(|entry| entry.kind == kind)
            .ok_or_else(|| invalid(format!("there is no connector `{kind}`")))
    }

    /// Every connector, and where each stands now.
    ///
    /// # Errors
    /// The MCP records cannot be read.
    pub fn list(self) -> seshat_core_types::Result<Vec<ConnectorState>> {
        let recorded: Vec<String> = self.host.mcp().list()?.into_iter().map(|config| config.id).collect();
        let status = self.host.mcp_status();
        let tools = self.host.mcp_tools();
        let signed_in = self.signed_in();
        let reading = matches!(self.host.github().agent_access(), Ok(GitHubAgentAccess::ReadOnly));
        Ok(self
            .host
            .connectors
            .iter()
            .map(|entry| {
                let id = entry.server_id();
                let started = status.iter().find(|status| status.id == id);
                let account = signed_in && entry.uses_github_account();
                let kept = recorded.contains(&id);
                // What the account serves runs while the agent may read; a key serves the others.
                let wanted = if account { reading } else { kept };
                let (state, last_error) = match (wanted, started) {
                    (false, _) => ("disconnected", None),
                    (true, Some(started)) if started.ok => ("connected", None),
                    (true, Some(started)) => ("error", started.error.clone()),
                    // The account's server is started just after the account is kept: not yet there is not a failure.
                    (true, None) if account => ("disconnected", None),
                    (true, None) => ("error", Some("it has not been started yet".to_owned())),
                };
                ConnectorState {
                    kind: entry.kind.clone(),
                    label: entry.label.clone(),
                    description: entry.description.clone(),
                    category: entry.category.clone(),
                    credential_label: entry.credential_label.clone(),
                    credential_url: entry.credential_url.clone(),
                    docs_url: entry.docs_url.clone(),
                    status: state,
                    last_error,
                    tools: tools
                        .iter()
                        .filter(|tool| tool.server == id)
                        .map(|tool| ConnectorTool {
                            name: tool.name.clone(),
                            description: tool.description.clone(),
                        })
                        .collect(),
                    account,
                    unused_key: account && kept,
                }
            })
            .collect())
    }

    /// Whether a GitHub account is connected.
    fn signed_in(self) -> bool {
        matches!(self.host.github().account(), Ok(Some(_)))
    }

    /// Keeps `key` for the connector `kind`, starts the MCP servers again, and answers how it now stands (connected
    /// with its tools, or in error with why). The key is kept as a secret, never in the settings.
    ///
    /// # Errors
    /// There is no such connector, the key is empty, or the records cannot be written.
    pub async fn connect(self, kind: &str, key: &str) -> seshat_core_types::Result<ConnectorState> {
        let entry = self.entry(kind)?;
        if entry.uses_github_account() {
            return Err(invalid(format!(
                "{} uses the account you connect: no key is typed for it",
                entry.label
            )));
        }
        let key = key.trim();
        if key.is_empty() {
            return Err(invalid(format!("{} needs its {}", entry.label, entry.credential_label)));
        }
        let id = entry.server_id();
        let mcp = self.host.mcp();
        mcp.upsert(McpServerConfig::new(
            id.clone(),
            McpTransport::Http {
                url: entry.mcp_url.clone(),
            },
        ))?;
        let mut values = BTreeMap::new();
        values.insert("Authorization".to_owned(), format!("Bearer {key}"));
        mcp.set_values(&id, &values)?;
        self.host.mcp_reload(&CancellationToken::new()).await?;
        self.state(kind)
    }

    /// Forgets the connector's key and stops its server; `false` when it was not connected.
    ///
    /// # Errors
    /// There is no such connector, or the records cannot be written.
    pub async fn disconnect(self, kind: &str) -> seshat_core_types::Result<bool> {
        let entry = self.entry(kind)?;
        if !self.host.mcp().remove(&entry.server_id())? {
            return Ok(false);
        }
        // An unused key forgotten while the account serves the connector changes nothing that runs.
        if !(entry.uses_github_account() && self.signed_in()) {
            self.host.mcp_reload(&CancellationToken::new()).await?;
        }
        Ok(true)
    }

    fn state(self, kind: &str) -> seshat_core_types::Result<ConnectorState> {
        self.list()?
            .into_iter()
            .find(|state| state.kind == kind)
            .ok_or_else(|| invalid(format!("there is no connector `{kind}`")))
    }
}
