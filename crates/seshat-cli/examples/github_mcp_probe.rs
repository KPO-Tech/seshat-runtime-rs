//! A real trial for step 22.1d (never run by `cargo test`): does GitHub's hosted MCP server take the user token of the
//! "Seshat Studio" GitHub App?
//!
//! ```sh
//! cargo run -p seshat-cli --example github_mcp_probe
//! ```
//!
//! It signs in with the device flow (the person types the code on GitHub), keeps the connection **in memory only**,
//! asks the server for its tools, plain and read-only, and calls two tools that only read. Nothing is stored and no
//! token is printed; the token goes to GitHub's API and to its MCP server. The output can be copied into the roadmap:
//! it holds the login, the accounts the app is installed on and one repository's name.

#![allow(clippy::print_stdout)] // a probe prints what it found

use std::collections::HashMap;
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_mcp::http::HttpConfig;
use seshat_agent_mcp::{McpOptions, McpServer};
use seshat_core_egress::EgressPolicy;
use seshat_host::{CancellationToken, Host, Secrets};

/// GitHub's hosted MCP server.
const SERVER: &str = "https://api.githubcopilot.com/mcp/";

/// The secrets of this run, gone with it.
#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl Memory {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Secrets for Memory {
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
        Ok(self.lock().get(name).cloned())
    }

    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
        self.lock().insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        Ok(self.lock().remove(name).is_some())
    }
}

/// `text` without the token, on one line, cut short.
fn shown(text: &str, token: &str) -> String {
    text.replace(token, "<token>")
        .replace('\n', " ")
        .chars()
        .take(300)
        .collect()
}

/// A server at `url` with the token, `read_only` asked by its header.
fn server(url: &str, token: &str, read_only: bool) -> Arc<McpServer> {
    let mut config = HttpConfig::new(url)
        .header("Authorization", format!("Bearer {token}"))
        .with_egress(Arc::new(EgressPolicy::allow_all()));
    if read_only {
        config = config.header("X-MCP-Readonly", "true");
    }
    McpServer::http(
        "github",
        config,
        McpOptions::default().with_timeout(Duration::from_secs(30)),
    )
}

/// Connects, says who answered and what it offers.
async fn offers(what: &str, server: &Arc<McpServer>, token: &str, cancel: &CancellationToken) {
    println!("\n== {what}");
    let client = match server.client().await {
        Ok(client) => client,
        Err(error) => {
            println!("   connection refused: {}", shown(error.message(), token));
            return;
        }
    };
    let info = client.info();
    println!(
        "   server: {} {} (protocol {})",
        info.name, info.version, info.protocol_version
    );
    match client.list_tools(cancel).await {
        Ok(tools) => {
            let writing: Vec<&str> = tools
                .iter()
                .filter(|tool| !tool.read_only)
                .map(|tool| tool.name.as_str())
                .collect();
            println!(
                "   {} tools, {} marked read-only, {} not",
                tools.len(),
                tools.len() - writing.len(),
                writing.len()
            );
            if !writing.is_empty() {
                println!("   not read-only: {}", writing.join(", "));
            }
        }
        Err(error) => println!("   no tool list: {}", shown(error.message(), token)),
    }
}

/// Calls a tool that only reads and says whether it worked; what it read is not printed.
async fn call(server: &Arc<McpServer>, name: &str, arguments: Value, token: &str, cancel: &CancellationToken) {
    let output = server.call(name, arguments, cancel).await;
    let text = output.text_content();
    if output.is_error {
        println!("   {name}: FAILED: {}", shown(&text, token));
    } else {
        println!("   {name}: ok ({} characters answered)", text.chars().count());
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let secrets = Arc::new(Memory::default());
    let host = Host::open(folder.path())?
        .with_secrets(Arc::clone(&secrets) as Arc<dyn Secrets>)
        .with_github_app(seshat_cli::github_app::app());
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            stop.cancel();
        }
    });

    let code = host.github().start_sign_in().await?;
    println!("Open {} and type this code: {}", code.verification_url, code.user_code);
    println!("Waiting for the authorization (Ctrl-C stops)...");
    let account = host.github().finish_sign_in(&code, &cancel).await?;
    println!("Signed in as {}", account.login);

    let mut repository = None;
    if let Some(found) = host.github().installations(&cancel).await? {
        for installation in &found.items {
            println!(
                "Installed on {} ({} repositories read)",
                installation.account,
                installation.repositories.len()
            );
        }
        // A private repository shows the most: reading it needs the app's rights.
        let all = || found.items.iter().flat_map(|installation| &installation.repositories);
        repository = all()
            .find(|repository| repository.private)
            .or_else(|| all().next())
            .cloned();
    }

    // The probe's own secrets: the host gives a token to nobody, the program that keeps them can read what it kept.
    let kept = secrets.get("github:account")?.ok_or("nothing was kept")?;
    let token = serde_json::from_str::<Value>(&kept)?["access_token"]
        .as_str()
        .ok_or("no token was kept")?
        .to_owned();

    offers("The server, as it is", &server(SERVER, &token, false), &token, &cancel).await;
    offers(
        "Read-only by its address",
        &server(&format!("{SERVER}readonly"), &token, false),
        &token,
        &cancel,
    )
    .await;
    let read_only = server(SERVER, &token, true);
    offers("Read-only by its header", &read_only, &token, &cancel).await;

    println!("\n== Reading, through the read-only server");
    call(&read_only, "get_me", json!({}), &token, &cancel).await;
    if let Some(repository) = repository
        && let Some((owner, name)) = repository.full_name.split_once('/')
    {
        println!(
            "   repository: {} (private: {})",
            repository.full_name, repository.private
        );
        let arguments = json!({"owner": owner, "repo": name});
        call(&read_only, "list_branches", arguments, &token, &cancel).await;
    }

    host.github().sign_out().await?;
    println!("\nDone. Nothing was kept; the token given to this run ends by itself within 8 hours.");
    Ok(())
}
