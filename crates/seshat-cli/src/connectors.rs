//! The connectors Studio offers (14.10e2): a product choice, so it lives in the app, not in the host. The list is
//! `SeshatOS`'s: a vendor joins it only once its hosted MCP server takes the person's own key as a bearer token (no OAuth
//! application of ours, no secret embedded), checked against the vendor's documentation.

use seshat_host::ConnectorEntry;

/// The connectors offered, in the order the page shows them.
#[must_use]
pub fn entries() -> Vec<ConnectorEntry> {
    vec![
        ConnectorEntry::new(
            "github",
            "GitHub",
            "Search repositories, read code and manage issues and pull requests.",
            "productivity",
            "Personal access token",
            "https://api.githubcopilot.com/mcp/",
        )
        // The account the person connects serves it (22.1d); a key typed before serves while none is connected.
        .github_account()
        .credential_url("https://github.com/settings/personal-access-tokens/new")
        .docs_url(
            "https://docs.github.com/en/copilot/how-tos/context/model-context-protocol/using-the-github-mcp-server",
        ),
        ConnectorEntry::new(
            "linear",
            "Linear",
            "Find, create and update Linear issues and projects.",
            "productivity",
            "Personal API key",
            "https://mcp.linear.app/mcp",
        )
        .credential_url("https://linear.app/settings/api")
        .docs_url("https://linear.app/docs/mcp"),
        ConnectorEntry::new(
            "airtable",
            "Airtable",
            "Read and write records in your Airtable bases.",
            "productivity",
            "Personal access token",
            "https://mcp.airtable.com/mcp",
        )
        .credential_url("https://airtable.com/create/tokens")
        .docs_url("https://airtable.com/developers/agents/mcp/other"),
        ConnectorEntry::new(
            "stripe",
            "Stripe",
            "Look up customers, payments and subscriptions in Stripe.",
            "payments",
            "Restricted API key",
            "https://mcp.stripe.com",
        )
        .credential_url("https://dashboard.stripe.com/apikeys")
        .docs_url("https://docs.stripe.com/mcp"),
    ]
}
