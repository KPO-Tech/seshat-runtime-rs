//! The `seshat-rs` binary: reads the process, builds the model, and hands over to the library.

// The binary's job is to print what the library says, and its help.
#![allow(clippy::print_stdout, clippy::print_stderr)]

mod serve_sandbox;

use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use seshat_agent_loop::session::SessionStore;
use seshat_agent_store::SqliteStore;
use seshat_cli::{
    Account, Answers, Command, Exit, FileTokenStore, HELP, Interrupt, Options, Provider, Sink, chat_hosted, egress,
    login, parse, run_hosted,
};
use seshat_model_api::anthropic::{AnthropicConfig, AnthropicModel};
use seshat_model_api::codex::auth::{ChatGptAuth, ChatGptSession, TokenStore as _};
use seshat_model_api::codex::{CodexConfig, CodexModel};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};
use seshat_model_local::ollama::{OllamaEngine, OllamaModel, OllamaOptions};

fn model(options: &Options) -> seshat_core_types::Result<Arc<dyn Model>> {
    let egress = egress(options);
    Ok(match options.provider {
        Provider::OpenAi => {
            let mut config = OpenAiConfig::new(&options.base_url, &options.model).with_egress(egress);
            if let Some(key) = &options.api_key {
                config = config.with_api_key(key);
            }
            Arc::new(OpenAiModel::new(config)?)
        }
        Provider::Anthropic => {
            let mut config = AnthropicConfig::new(&options.base_url, &options.model).with_egress(egress);
            if let Some(key) = &options.api_key {
                config = config.with_api_key(key);
            }
            Arc::new(AnthropicModel::new(config)?)
        }
        Provider::Ollama => {
            let client = seshat_core_egress::EgressClient::new(Arc::clone(&egress), Duration::from_secs(10))?;
            let mut settings = OllamaOptions::default();
            if let Some(num_ctx) = options.num_ctx {
                settings = settings.with_num_ctx(num_ctx);
            }
            Arc::new(OllamaModel::new(
                OllamaEngine::new(client, &options.base_url),
                &options.model,
                settings,
            ))
        }
        Provider::ChatGpt => {
            let auth = ChatGptAuth::new(Arc::clone(&egress))?.with_issuer(&options.account.issuer);
            let store = Arc::new(FileTokenStore::new(&options.account.tokens_file));
            let session = Arc::new(ChatGptSession::new(auth, store));
            Arc::new(CodexModel::new(
                CodexConfig::new(&options.model, session)
                    .with_base_url(&options.base_url)
                    .with_egress(egress),
            )?)
        }
        // Lists the directory, then answers: the whole path, with no network.
        _ => Arc::new(ScriptedModel::new([
            Turn::tool_call("call_1", "list_dir", json!({})),
            Turn::text("That is what this directory holds (a scripted answer: no model was called)."),
        ])),
    })
}

/// Signs in, or forgets the sign-in.
async fn account(account: &Account, sign_in: bool, err: &Sink, cancel: &CancellationToken) -> Exit {
    let store = FileTokenStore::new(&account.tokens_file);
    if !sign_in {
        return match store.clear().await {
            Ok(()) => {
                eprintln!("Signed out.");
                Exit::Finished
            }
            Err(error) => {
                eprintln!("seshat-rs: {}", error.message());
                Exit::Failed
            }
        };
    }
    match ChatGptAuth::new(Arc::default()) {
        Ok(auth) => login(&auth.with_issuer(&account.issuer), &store, err, cancel).await,
        Err(error) => {
            eprintln!("seshat-rs: {}", error.message());
            Exit::Failed
        }
    }
}

/// The model of `options`, or `None` after saying why not.
fn ready_model(options: &Options) -> Option<Arc<dyn Model>> {
    match model(options) {
        Ok(model) => Some(model),
        Err(error) => {
            eprintln!("seshat-rs: {}", error.message());
            None
        }
    }
}

/// A run of `options`.
async fn one_shot(options: &Options, err: Sink, cancel: CancellationToken) -> Exit {
    let Some(model) = ready_model(options) else {
        return Exit::Failed;
    };
    // Without a terminal there is no one to answer a question: changes are denied.
    let answers = if std::io::stdin().is_terminal() {
        Answers::Ask(Box::new(std::io::BufReader::new(std::io::stdin())))
    } else {
        Answers::Nobody
    };
    let out: Sink = Arc::new(Mutex::new(std::io::stdout()));
    run_hosted(options, model, answers, out, err, cancel).await
}

/// A chat of `options`, kept in its sessions file.
async fn conversation(options: &Options, err: Sink, interrupt: Interrupt) -> Exit {
    let opened = options
        .sessions_file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .map_err(|error| seshat_core_types::Error::new(seshat_core_types::ErrorKind::Storage, error.to_string()))
        .and_then(|()| SqliteStore::open(&options.sessions_file));
    let store = match opened {
        Ok(store) => store,
        Err(error) => {
            eprintln!("seshat-rs: {}", error.message());
            return Exit::Failed;
        }
    };
    let Some(model) = ready_model(options) else {
        return Exit::Failed;
    };
    let ask = std::io::stdin().is_terminal();
    let input = Box::new(std::io::BufReader::new(std::io::stdin()));
    let out: Sink = Arc::new(Mutex::new(std::io::stdout()));
    // The one database keeps the conversations and the memory.
    let store = Arc::new(store);
    chat_hosted(
        options,
        model,
        input,
        ask,
        Arc::clone(&store) as Arc<dyn SessionStore>,
        Some(store as Arc<dyn seshat_agent_memory::Memories>),
        out,
        err,
        interrupt,
    )
    .await
}

/// Opens the terminal client on `options`: a new conversation, the host and the model built here, the terminal owned by
/// `seshat_tui::run` on this thread while the runtime's threads keep the engine going.
#[cfg(feature = "tui")]
fn tui(options: &Options, runtime: &tokio::runtime::Runtime) -> Exit {
    use seshat_host::NewSession;

    let opened = runtime.block_on(async {
        if let Some(parent) = options.sessions_file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let store = Arc::new(SqliteStore::open(&options.sessions_file).map_err(|error| error.message().to_owned())?);
        let sessions: Arc<dyn SessionStore> = store;
        let host = seshat_cli::open_host(options, sessions, None).await?;
        let project = seshat_cli::project_of(&host, options).map_err(|error| error.message().to_owned())?;
        let session = host
            .sessions()
            .create(NewSession {
                project: Some(project),
                ..NewSession::default()
            })
            .await
            .map_err(|error| error.message().to_owned())?;
        Ok::<_, String>((host, session.id))
    });
    let (host, session) = match opened {
        Ok(opened) => opened,
        Err(problem) => {
            eprintln!("seshat-rs: {problem}");
            return Exit::Failed;
        }
    };
    let Some(model) = ready_model(options) else {
        return Exit::Failed;
    };
    // What the header says about the sandbox: the settings the host resolved, not a guess.
    let confined = host.sandbox_settings().is_ok_and(|settings| settings.enabled);
    let folder = std::fs::canonicalize(&options.dir)
        .unwrap_or_else(|_| options.dir.clone())
        .display()
        .to_string();
    // Windows' canonical paths carry the `\\?\` prefix, which says nothing to a person.
    let folder = folder.strip_prefix(r"\\?\").map_or(folder.clone(), str::to_owned);
    // What the providers page says of the key: the variable that held it, never the key itself. A run reads
    // `SESHAT_API_KEY` first, then the variable the configuration file names.
    let key = options.api_key.as_ref().and_then(|_| {
        std::env::var("SESHAT_API_KEY")
            .ok()
            .filter(|key| !key.trim().is_empty())
            .map(|_| "SESHAT_API_KEY".to_owned())
            .or_else(|| options.config.api_key_env.clone())
    });
    // The catalogue the panel reads the model's window and its price from: the fetched one when the cache has it, else
    // the embedded snapshot. It is the page's, not the host's: a listing changes nothing a turn does.
    let catalog = seshat_model_catalog::Catalog::load(options.sessions_file.parent())
        .ok()
        .map(Arc::new);
    let tui = seshat_tui::Options {
        folder,
        provider: format!("{:?}", options.provider).to_lowercase(),
        model: options.model.clone(),
        base_url: options.base_url.clone(),
        key,
        catalog,
        confined,
        policy: seshat_cli::policy(options),
        max_turns: options.max_turns,
        context_budget: options.context,
        session,
        host: Arc::new(host),
        model_client: model,
    };
    let ran = seshat_tui::run(runtime.handle().clone(), &tui);
    // A turn left running is stopped first, so that it starts no browser again.
    tui.host.interrupt(&tui.session);
    // The browsers and the MCP servers are closed, not killed with the program: a browser's temporary profile is
    // removed, and one writes its cookies down as it closes.
    runtime.block_on(async { tokio::join!(tui.host.close_browsers(), tui.host.close_mcp_servers()) });
    match ran {
        Ok(()) => Exit::Finished,
        Err(error) => {
            eprintln!("seshat-rs: the terminal: {error}");
            Exit::Failed
        }
    }
}

/// Without the feature `tui`, there is no terminal client to open.
#[cfg(not(feature = "tui"))]
fn tui(_options: &Options, _runtime: &tokio::runtime::Runtime) -> Exit {
    eprintln!("seshat-rs: this build has no terminal client (it was built without the feature `tui`)");
    Exit::Usage
}

/// The host over HTTP until Ctrl-C. The first line of standard output is a JSON object with the address and the token,
/// for the program that started it; a token it gave on the standard input is not said back.
async fn serve_host(options: &seshat_cli::ServeOptions, cancel: CancellationToken) -> Exit {
    let token = if options.token_stdin {
        // Read before anything starts: the program that starts the host writes it at once.
        match seshat_cli::token_line(std::io::stdin().lock()) {
            Ok(token) => token,
            Err(problem) => {
                eprintln!("seshat-rs: {problem}");
                return Exit::Usage;
            }
        }
    } else {
        options.token.clone().unwrap_or_else(seshat_serve::random_token)
    };
    let host = match seshat_host::Host::open(&options.data_dir) {
        // The skill repositories and the connectors the window offers to install: a product choice that lives with the program the
        // window starts, not in the host library.
        Ok(host) => host
            .with_detected_browser()
            .with_detected_pnpm()
            .with_skill_catalog(seshat_cli::skill_catalog::entries())
            .with_connectors(seshat_cli::connectors::entries())
            .with_github_app(seshat_cli::github_app::app()),
        Err(error) => {
            eprintln!("seshat-rs: {}", error.message());
            return Exit::Failed;
        }
    };
    // The keys a person types go to the system's credential store (Windows, Linux) instead of a file.
    #[cfg(any(windows, target_os = "linux"))]
    let host = {
        let (host, problem) = seshat_cli::keychain::use_credential_store(
            host,
            std::env::var("SESHAT_KEYCHAIN_SERVICE")
                .ok()
                .filter(|s| !s.is_empty())
                .as_deref(),
            std::path::Path::new(&options.data_dir),
        );
        if let Some(problem) = problem {
            eprintln!("seshat-rs: [{problem}]");
        }
        host
    };
    // Real people use this host: with no local title model, the chat's own model names their sessions (their setting wins).
    if let Err(error) = host.chat_titles_by_default() {
        eprintln!("seshat-rs: [titles: {}]", error.message());
    }
    if let Err(error) = host.searxng_detection_by_default() {
        eprintln!("seshat-rs: [search: {}]", error.message());
    }
    let host = match seshat_model_catalog::Catalog::load(Some(&options.data_dir)) {
        Ok(catalog) => host.with_catalog(Arc::new(catalog)),
        Err(error) => {
            eprintln!("seshat-rs: [catalog: {error}]");
            host
        }
    };
    let listener = match tokio::net::TcpListener::bind(&options.addr).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("seshat-rs: cannot listen on {}: {error}", options.addr);
            return Exit::Failed;
        }
    };
    let bound = listener
        .local_addr()
        .map_or_else(|_| options.addr.clone(), |a| a.to_string());
    let mut first = json!({"addr": bound, "data_dir": options.data_dir});
    // Whoever gave it knows it, and a desktop keeps what a program prints in its logs.
    if !options.token_stdin {
        first["token"] = json!(token);
    }
    println!("{first}");
    let config = seshat_serve::ServeConfig::new(token);
    // A window that starts this program keeps its standard input open: when the window goes, even by a crash or a kill, the pipe closes and
    // the host stops with it (closing its browsers as it goes) instead of staying behind with its port and its data folder in use.
    if std::env::var_os("SESHAT_EXIT_WITH_PARENT").is_some() {
        let on_eof = cancel.clone();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            on_eof.cancel();
        });
    }
    let stop = async move { cancel.cancelled().await };
    let host = Arc::new(host);
    // The sandbox the agent's commands run in, started in the background (a turn sent meanwhile waits for it).
    serve_sandbox::start(&host, &options.data_dir);
    // The MCP servers and connectors the person added run from the start: without it the agent had none of their tools after a
    // restart until the Plugins page started them again.
    let mcp_host = Arc::clone(&host);
    tokio::spawn(async move {
        if let Err(error) = mcp_host.mcp_reload(&CancellationToken::new()).await {
            eprintln!("seshat-rs: [the MCP servers could not be started: {error}]");
        }
    });
    // A SearXNG on this machine is set up and turned on, when the person never set one up.
    let search_host = Arc::clone(&host);
    tokio::spawn(async move {
        search_host.detect_searxng().await;
    });
    let served = seshat_serve::serve(Arc::clone(&host), listener, config, stop).await;
    // A browser writes its cookies down as it closes, the host's own or one an MCP server started: both are closed, not
    // killed, side by side since the app that started this program waits a few seconds only.
    tokio::join!(host.close_browsers(), host.close_mcp_servers());
    match served {
        Ok(()) => Exit::Finished,
        Err(error) => {
            eprintln!("seshat-rs: {error}");
            Exit::Failed
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args, |name| std::env::var(name).ok()) {
        Ok(Command::Help) => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("seshat-rs {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(command) => command,
        Err(problem) => {
            eprintln!("seshat-rs: {problem}\n\n{HELP}");
            return ExitCode::from(Exit::Usage.code());
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("seshat-rs: no async runtime: {error}");
            return ExitCode::from(Exit::Failed.code());
        }
    };
    // The terminal client takes this thread; the runtime's own threads keep the engine going.
    if let Command::Tui(options) = &command {
        return ExitCode::from(tui(options, &runtime).code());
    }
    let exit = runtime.block_on(async {
        let cancel = CancellationToken::new();
        let stopper = cancel.clone();
        let interrupt = Interrupt::new();
        let stops = interrupt.clone();
        // Each Ctrl-C stops the answer in progress; a one-shot run ends with it.
        tokio::spawn(async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                eprintln!("\n[cancelling]");
                stops.fire();
                stopper.cancel();
            }
        });
        let err: Sink = Arc::new(Mutex::new(std::io::stderr()));
        match &command {
            Command::Run(options) => one_shot(options, Arc::clone(&err), cancel).await,
            Command::Chat(options) => conversation(options, Arc::clone(&err), interrupt).await,
            Command::Serve(options) => serve_host(options, cancel).await,
            Command::Login(account_) => account(account_, true, &err, &cancel).await,
            Command::Logout(account_) => account(account_, false, &err, &cancel).await,
            _ => Exit::Usage,
        }
    });
    ExitCode::from(exit.code())
}
