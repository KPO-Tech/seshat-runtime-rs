//! `seshat-rs`, a command-line agent: one prompt, the answer streamed, the tools it uses shown, changes asked first.
//!
//! The binary only reads the process (arguments, variables, the terminal, Ctrl-C) and builds the model; everything
//! else is here, so it runs the same way under tests, with a scripted model and in-memory input and output.

use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

mod chat;
pub mod config;
pub mod connectors;
pub mod github_app;
mod hosted;
#[cfg(any(windows, target_os = "linux"))]
pub mod keychain;
mod prepare;
#[cfg(any(windows, target_os = "linux"))]
pub mod seal;
pub mod skill_catalog;

pub use chat::{Interrupt, chat};
pub use config::Config;
pub use hosted::{chat_hosted, open_host, project_of, run_hosted};
pub use prepare::{Memory, Prepared, egress, prepare};

use futures_util::StreamExt;
use seshat_agent_loop::approval::{Approver, HumanApprover};
use seshat_agent_loop::context::ContextPolicy;
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, AgentStream, Limits, Stop};
use seshat_agent_tools::ToolRegistry;
use seshat_core_human::{Answer, ApprovalAsk, Ask, Decision, Human, HumanFuture, Question, Reply};
use seshat_core_types::{Event, Message, ToolResultContent};
use seshat_model_api::codex::CODEX_BASE_URL;
use seshat_model_api::codex::auth::{ChatGptAuth, ISSUER, TokenStore};
use seshat_model_api::{CancellationToken, Model};
use seshat_tools_files::fs::{self, FileStates, Grep};
use seshat_tools_process::jobs::{JobLimits, Jobs};
use seshat_tools_process::process::Executor;
use seshat_tools_process::shell::{Bash, Shell, ShellKind};
use seshat_tools_work::ask::AskUserQuestion;

/// What the agent is told.
pub(crate) const INSTRUCTIONS: &str = "You work in the user's directory with your tools: list, search and read files before \
you answer, and change a file or run a command only when the task needs it. Answer briefly.";

/// The longest tool input shown on stderr.
const SHOWN_INPUT: usize = 200;

/// What `seshat-rs serve` is asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServeOptions {
    /// The address to listen on (a loopback one by default).
    pub addr: String,
    /// The host's data folder: its own, apart from the command line's (`<home>/.seshat-rs/host`).
    pub data_dir: PathBuf,
    /// The bearer token the routes need; chosen at random when absent.
    pub token: Option<String>,
    /// The token is the first line of the standard input ([`token_line`]): a command line is read by every program of
    /// the person, the commands of the agent included, and a pipe is not.
    pub token_stdin: bool,
}

/// The longest token read from the standard input.
const TOKEN_LIMIT: u64 = 4096;

/// The token in the first line of `from`, which is read no further.
///
/// # Errors
/// There is no line, or it is not a token: empty, longer than 4,096 characters, or holding something else than visible
/// ASCII, which no header carries. The message never repeats what was read.
pub fn token_line(from: impl BufRead) -> Result<String, &'static str> {
    let mut line = String::new();
    // Two bytes past the limit are enough to know that a line is too long, whatever ends it.
    std::io::Read::take(from, TOKEN_LIMIT + 2)
        .read_line(&mut line)
        .map_err(|_| "the standard input could not be read")?;
    let token = line.strip_suffix('\n').unwrap_or(&line);
    let token = token.strip_suffix('\r').unwrap_or(token);
    if token.is_empty() {
        return Err("the standard input gave no token");
    }
    if token.len() as u64 > TOKEN_LIMIT || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("the first line of the standard input is not a token");
    }
    Ok(token.to_owned())
}

/// The help text.
pub const HELP: &str = "seshat-rs: an agent in the terminal.

Usage: seshat-rs [options] <prompt>
       seshat-rs chat [--resume <id>|last]   a conversation, kept between runs
       seshat-rs tui    the client in a terminal: the conversation, streamed
       seshat-rs serve [--addr <a>] [--data-dir <d>] [--token-stdin]   the host over HTTP, for the SeshatOS frontend:
                        its token is the first line of the input, or --token <t>, which other programs can read
       seshat-rs login     sign in with a ChatGPT account (then --provider chatgpt)
       seshat-rs logout    forget that sign-in

Options:
  --provider <name>   openai, anthropic, chatgpt, ollama or scripted (SESHAT_PROVIDER)
  --base-url <url>    the API root (SESHAT_BASE_URL); default: the provider's public API
  --model <id>        the model (SESHAT_MODEL)
  --num-ctx <tokens>  the context window an ollama model is loaded with (default: Ollama's own)
  --dir <path>        the directory it works in (SESHAT_WORKDIR); default: the current one
  --auto              run changes (writes, commands) without asking (SESHAT_AUTO=1)
  --max-turns <n>     the most model calls per answer (default 30)
  --context <tokens>  the context budget of a chat (default 100000)
  -h, --help          this text
  -V, --version       the version

The API key is read from SESHAT_API_KEY only. `ollama` needs none and talks to OLLAMA_HOST (default http://localhost:11434).
`scripted` needs no network: a smoke test.
Exit codes: 0 finished, 1 failed, 2 bad usage, 3 a limit reached, 4 the model refused, 130 cancelled.";

/// Which provider answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Provider {
    /// An OpenAI-compatible host.
    OpenAi,
    /// The Anthropic Messages API.
    Anthropic,
    /// A canned answer, no network.
    Scripted,
    /// The Codex backend of a `ChatGPT` account, after `seshat-rs login`.
    ChatGpt,
    /// A local Ollama server.
    Ollama,
}

/// Where the `ChatGPT` sign-in happens and its tokens are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Account {
    /// The sign-in service (`SESHAT_CHATGPT_ISSUER` for a test server).
    pub issuer: String,
    /// The file holding the tokens: `<home>/.seshat-rs/chatgpt.json`.
    pub tokens_file: PathBuf,
}

/// What one run is asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// The provider.
    pub provider: Provider,
    /// The API root.
    pub base_url: String,
    /// The model id; empty for `scripted`.
    pub model: String,
    /// The key, from `SESHAT_API_KEY`.
    pub api_key: Option<String>,
    /// The context window an `ollama` model is loaded with; `None` keeps Ollama's default.
    pub num_ctx: Option<u32>,
    /// The directory it works in.
    pub dir: PathBuf,
    /// Whether changes run without asking.
    pub auto: bool,
    /// The most model calls.
    pub max_turns: u32,
    /// The prompt.
    pub prompt: String,
    /// The `ChatGPT` account, for `chatgpt`.
    pub account: Account,
    /// The context budget of a chat, in tokens.
    pub context: u64,
    /// The session a chat goes on with: an id, or `last`.
    pub resume: Option<String>,
    /// Where chats are kept: `<home>/.seshat-rs/sessions.db`.
    pub sessions_file: PathBuf,
    /// The configuration file, read.
    pub config: Config,
    /// The search providers, their keys resolved, in order.
    pub search: Vec<SearchSetting>,
}

/// A search provider ready to use: its kind and its key or address. The key never shows in `Debug`.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchSetting {
    /// Which service.
    pub kind: config::SearchKind,
    /// Its key, or its address for `SearXNG`.
    pub value: String,
}

impl std::fmt::Debug for SearchSetting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = if self.kind == config::SearchKind::Searxng {
            self.value.as_str()
        } else {
            "<redacted>"
        };
        f.debug_struct("SearchSetting")
            .field("kind", &self.kind)
            .field("value", &value)
            .finish()
    }
}

/// What the command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Command {
    /// A run.
    Run(Options),
    /// A conversation, new or resumed.
    Chat(Options),
    /// The terminal client, on a new conversation.
    Tui(Options),
    /// The host over HTTP, for the `SeshatOS` frontend.
    Serve(ServeOptions),
    /// Sign in with a `ChatGPT` account.
    Login(Account),
    /// Forget the `ChatGPT` sign-in.
    Logout(Account),
    /// The help text.
    Help,
    /// The version.
    Version,
}

/// Reads the arguments (without the program name) and the variables `env` gives.
///
/// # Errors
///
/// What is wrong with them, to print with the help.
// One flat list of flags, then their precedence over the variables and the file: clearer in one place than split.
#[allow(clippy::too_many_lines)]
pub fn parse(args: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Command, String> {
    let var = |name: &str| env(name).filter(|value| !value.is_empty());
    if args.first().is_some_and(|word| word == "serve") {
        return parse_serve(&args[1..], &var);
    }
    let mut provider = var("SESHAT_PROVIDER");
    let mut base_url = var("SESHAT_BASE_URL");
    let mut model = var("SESHAT_MODEL");
    let mut dir = var("SESHAT_WORKDIR");
    let mut auto = var("SESHAT_AUTO").as_deref() == Some("1");
    let mut resume = None;
    let mut prompt = Vec::new();
    let mut literal = false;
    let mut config_file = var("SESHAT_CONFIG");
    let mut max_turns_flag = None;
    let mut context_flag = None;
    let mut num_ctx_flag = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |flag: &str| rest.next().cloned().ok_or_else(|| format!("`{flag}` needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "--provider" => provider = Some(value(arg)?),
            "--base-url" => base_url = Some(value(arg)?),
            "--model" => model = Some(value(arg)?),
            "--dir" => dir = Some(value(arg)?),
            "--auto" => auto = true,
            "--resume" => resume = Some(value(arg)?),
            "--config" => config_file = Some(value(arg)?),
            "--context" => context_flag = Some(number(arg, &value(arg)?, 1_000)?),
            "--num-ctx" => {
                num_ctx_flag =
                    Some(u32::try_from(number(arg, &value(arg)?, 512)?).map_err(|_| "`--num-ctx` is too large")?);
            }
            "--max-turns" => {
                max_turns_flag =
                    Some(u32::try_from(number(arg, &value(arg)?, 1)?).map_err(|_| "`--max-turns` is too large")?);
            }
            "--api-key" => {
                return Err(
                    "the key is read from SESHAT_API_KEY only: a flag would show in the process list".to_owned(),
                );
            }
            "--" => {
                literal = true;
                prompt.extend(rest.by_ref().cloned());
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            word => prompt.push(word.to_owned()),
        }
    }
    let home = var("SESHAT_HOME")
        .or_else(|| var("HOME"))
        .or_else(|| var("USERPROFILE"));
    let state = PathBuf::from(home.unwrap_or_else(|| ".".to_owned())).join(".seshat-rs");
    let account = Account {
        issuer: var("SESHAT_CHATGPT_ISSUER").unwrap_or_else(|| ISSUER.to_owned()),
        tokens_file: state.join("chatgpt.json"),
    };
    let chat = prompt.len() == 1 && prompt[0] == "chat" && !literal;
    // `tui` opens the terminal client; it takes no words of its own.
    let tui = prompt.len() == 1 && prompt[0] == "tui" && !literal;
    if tui {
        prompt.clear();
    }
    if resume.is_some() && !chat {
        return Err("`--resume` goes with `chat`".to_owned());
    }
    // `login` and `logout` alone are commands; `-- login` is a prompt.
    if let [word] = prompt.as_slice() {
        match word.as_str() {
            "login" if !literal => return Ok(Command::Login(account)),
            "logout" if !literal => return Ok(Command::Logout(account)),
            _ => {}
        }
    }
    // The file: the one named (it must exist), or the default one (when there is one).
    let config = match &config_file {
        Some(path) => Config::load(std::path::Path::new(path), true)?,
        None => Config::load(&state.join("config.toml"), false)?,
    }
    .unwrap_or_default();
    let provider = provider.or_else(|| config.provider.clone());
    let model = model.or_else(|| config.model.clone());
    let base_url = base_url.or_else(|| config.base_url.clone());
    let max_turns = max_turns_flag.or(config.max_turns).unwrap_or(30);
    let context = context_flag.or(config.context).unwrap_or(100_000);
    let num_ctx = num_ctx_flag.or(config.num_ctx);
    let api_key = var("SESHAT_API_KEY").or_else(|| config.api_key_env.as_deref().and_then(var));
    let search = search_settings(&config, &var);
    let prompt = if chat { String::new() } else { prompt.join(" ") };
    if prompt.trim().is_empty() && !chat && !tui {
        return Err("no prompt".to_owned());
    }
    let provider = provider_named(provider.as_deref())?;
    let model = model.unwrap_or_default();
    if provider != Provider::Scripted && model.is_empty() {
        return Err("no model: set --model or SESHAT_MODEL".to_owned());
    }
    let base_url = base_url.unwrap_or_else(|| match provider {
        Provider::Anthropic => "https://api.anthropic.com/v1".to_owned(),
        Provider::ChatGpt => CODEX_BASE_URL.to_owned(),
        Provider::Ollama => seshat_model_local::ollama::resolve_url(var("OLLAMA_HOST").as_deref()),
        _ => "https://api.openai.com/v1".to_owned(),
    });
    let options = Options {
        provider,
        base_url,
        model,
        api_key,
        num_ctx,
        dir: PathBuf::from(dir.unwrap_or_else(|| ".".to_owned())),
        auto,
        max_turns,
        prompt,
        account,
        context,
        resume,
        sessions_file: state.join("sessions.db"),
        config,
        search,
    };
    Ok(if chat {
        Command::Chat(options)
    } else if tui {
        Command::Tui(options)
    } else {
        Command::Run(options)
    })
}

/// The search providers: the file's `[[web.search]]` in order (a provider whose variable is unset is left out), or,
/// without that list, the ones whose usual variable is set.
/// `seshat-rs serve [--addr <a>] [--data-dir <d>] [--token-stdin | --token <t>]`.
fn parse_serve(args: &[String], var: &impl Fn(&str) -> Option<String>) -> Result<Command, String> {
    let home = var("SESHAT_HOME")
        .or_else(|| var("HOME"))
        .or_else(|| var("USERPROFILE"));
    let mut options = ServeOptions {
        addr: "127.0.0.1:8090".to_owned(),
        data_dir: PathBuf::from(home.unwrap_or_else(|| ".".to_owned()))
            .join(".seshat-rs")
            .join("host"),
        token: var("SESHAT_SERVE_TOKEN"),
        token_stdin: false,
    };
    let mut named = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |flag: &str| rest.next().cloned().ok_or_else(|| format!("`{flag}` needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--addr" => options.addr = value(arg)?,
            "--data-dir" => options.data_dir = PathBuf::from(value(arg)?),
            "--token" => {
                named = true;
                options.token = Some(value(arg)?).filter(|t| !t.is_empty());
            }
            "--token-stdin" => options.token_stdin = true,
            other => return Err(format!("unknown option `{other}` for `serve`")),
        }
    }
    if options.token_stdin {
        if named {
            return Err("`--token-stdin` and `--token` each give the token: use one".to_owned());
        }
        // What is given on the input is the token, whatever the environment says.
        options.token = None;
    }
    Ok(Command::Serve(options))
}

fn search_settings(config: &Config, var: &impl Fn(&str) -> Option<String>) -> Vec<SearchSetting> {
    use config::SearchKind;
    let listed = config.web.as_ref().map(|web| web.search.as_slice()).unwrap_or_default();
    if listed.is_empty() {
        return [
            (SearchKind::Tavily, "TAVILY_API_KEY"),
            (SearchKind::Brave, "BRAVE_API_KEY"),
            (SearchKind::Searxng, "SEARXNG_URL"),
        ]
        .into_iter()
        .filter_map(|(kind, name)| var(name).map(|value| SearchSetting { kind, value }))
        .collect();
    }
    listed
        .iter()
        .filter_map(|provider| {
            let value = match provider.kind {
                SearchKind::Searxng => provider.url.clone(),
                _ => provider.key_env.as_deref().and_then(var),
            }?;
            Some(SearchSetting {
                kind: provider.kind,
                value,
            })
        })
        .collect()
}

/// The provider called `name`.
fn provider_named(name: Option<&str>) -> Result<Provider, String> {
    match name {
        Some("openai") => Ok(Provider::OpenAi),
        Some("anthropic") => Ok(Provider::Anthropic),
        Some("scripted") => Ok(Provider::Scripted),
        Some("chatgpt") => Ok(Provider::ChatGpt),
        Some("ollama") => Ok(Provider::Ollama),
        Some(other) => Err(format!(
            "unknown provider `{other}`: openai, anthropic, chatgpt, ollama or scripted"
        )),
        None => Err("no provider: set --provider or SESHAT_PROVIDER".to_owned()),
    }
}

/// The value of `flag`: a whole number, at least `min`.
fn number(flag: &str, text: &str, min: u64) -> Result<u64, String> {
    text.parse()
        .ok()
        .filter(|value| *value >= min)
        .ok_or_else(|| format!("`{flag}` needs a number of at least {min}, not `{text}`"))
}

/// How a run ended, as the process says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Exit {
    /// The model answered.
    Finished,
    /// The run failed.
    Failed,
    /// The command line was wrong.
    Usage,
    /// A limit stopped it: turns, tokens, time, or the model's output limit.
    Limit,
    /// The model declined.
    Refused,
    /// Ctrl-C.
    Cancelled,
}

impl Exit {
    /// The process exit code.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            Self::Finished => 0,
            Self::Failed => 1,
            Self::Usage => 2,
            Self::Limit => 3,
            Self::Refused => 4,
            Self::Cancelled => 130,
        }
    }

    fn of(stop: Stop) -> Self {
        match stop {
            Stop::Finished => Self::Finished,
            Stop::MaxTurns | Stop::TokenBudget | Stop::TimeLimit | Stop::OutputLimit => Self::Limit,
            Stop::Refused => Self::Refused,
            Stop::Cancelled => Self::Cancelled,
            _ => Self::Failed,
        }
    }
}

/// Where output goes: stdout and stderr, or buffers in tests.
pub type Sink = Arc<Mutex<dyn Write + Send>>;

pub(crate) fn lock<T: ?Sized>(sink: &Mutex<T>) -> MutexGuard<'_, T> {
    // Writing is all that happens under the lock, so a poisoned one is still usable.
    sink.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Who answers when a change is asked.
pub enum Answers {
    /// Lines read from here (the terminal), the question written to stderr.
    Ask(Box<dyn BufRead + Send>),
    /// No one: changes are denied.
    Nobody,
}

/// The input lines, shared by a chat and its approvals.
pub(crate) type Input = Arc<Mutex<Box<dyn BufRead + Send>>>;

/// The person at the terminal: a question or an approval on stderr, the answer one line of input.
pub(crate) struct LineHuman {
    input: Input,
    err: Sink,
}

impl LineHuman {
    pub(crate) fn new(input: Input, err: Sink) -> Self {
        Self { input, err }
    }

    /// One line of input, trimmed. The read blocks: it runs on its own thread, so Ctrl-C still cancels the run while
    /// it waits. `None` at the end of the input.
    async fn read_line(&self) -> Option<String> {
        let input = Arc::clone(&self.input);
        tokio::task::spawn_blocking(move || {
            let mut line = String::new();
            match lock(&input).read_line(&mut line) {
                Ok(0) | Err(_) => None,
                Ok(_) => Some(line.trim().to_owned()),
            }
        })
        .await
        .ok()
        .flatten()
    }

    fn show(&self, text: &str) {
        let mut err = lock(&self.err);
        let _ = write!(err, "{text}");
        let _ = err.flush();
    }

    async fn approve(&self, approval: &ApprovalAsk) -> Answer {
        self.show(&format!(
            "\n?? {} {}\n   [o]nce, [t]his tool for the run, anything else refuses: ",
            approval.tool,
            shown(&approval.input.to_string())
        ));
        Answer::Decision(
            match self.read_line().await.unwrap_or_default().to_lowercase().as_str() {
                "o" | "y" | "yes" => Decision::Once,
                "t" | "a" => Decision::Always,
                _ => Decision::deny("the user refused"),
            },
        )
    }

    async fn questions(&self, questions: &[Question]) -> Answer {
        let mut replies = Vec::with_capacity(questions.len());
        for (index, question) in questions.iter().enumerate() {
            let mut text = format!(
                "\n?? [{}/{}] {} {}\n",
                index + 1,
                questions.len(),
                question.header,
                question.question
            );
            for (number, option) in question.options.iter().enumerate() {
                let _ = write!(text, "   {}) {}", number + 1, option.label);
                if !option.description.is_empty() {
                    let _ = write!(text, " - {}", option.description);
                }
                text.push('\n');
            }
            text.push_str(if question.multi_select {
                "   numbers separated by commas, or your own answer: "
            } else {
                "   a number, or your own answer: "
            });
            self.show(&text);
            let Some(line) = self.read_line().await else {
                return Answer::Cancelled;
            };
            replies.push(reply_to(question, &line));
        }
        Answer::Replies(replies)
    }
}

/// What a line typed at a question means: option numbers (several only for a multi-select question), or the person's
/// own words, or nothing for an empty line.
fn reply_to(question: &Question, line: &str) -> Reply {
    if line.is_empty() {
        return Reply::default();
    }
    let numbers: Option<Vec<usize>> = line.split(',').map(|part| part.trim().parse::<usize>().ok()).collect();
    if let Some(numbers) = numbers
        && !numbers.is_empty()
        && numbers.iter().all(|n| (1..=question.options.len()).contains(n))
    {
        let labels = numbers
            .iter()
            .take(if question.multi_select { numbers.len() } else { 1 })
            .map(|n| question.options[n - 1].label.clone());
        return Reply::selected(labels);
    }
    Reply::custom(line)
}

impl Human for LineHuman {
    fn ask<'a>(&'a self, ask: &'a Ask) -> HumanFuture<'a> {
        Box::pin(async move {
            match ask {
                Ask::Questions(questions) => self.questions(questions).await,
                Ask::Approval(approval) => self.approve(approval).await,
                _ => Answer::Cancelled,
            }
        })
    }
}

/// `text` cut to [`SHOWN_INPUT`] characters.
fn shown(text: &str) -> String {
    if text.chars().count() <= SHOWN_INPUT {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(SHOWN_INPUT).collect();
    cut.push_str("...");
    cut
}

/// The tools of a run: files, `grep`, the shell (on Windows `PowerShell` too, beside a bash), and the background job
/// tools. The jobs live as long as the registry.
///
/// # Errors
///
/// A tool that cannot be registered (a name taken twice), which would be a bug.
pub fn tools() -> seshat_core_types::Result<ToolRegistry> {
    tools_with(None, &Jobs::on_host(JobLimits::default()), &FileStates::default())
}

/// The tools of a run, the shells running through `executor` (a sandbox) when there is one, their background
/// commands as `jobs`, and the file tools sharing `files` (the folders they keep out of reach).
pub(crate) fn tools_with(
    executor: Option<&Arc<dyn Executor>>,
    jobs: &Jobs,
    files: &FileStates,
) -> seshat_core_types::Result<ToolRegistry> {
    let mut tools = ToolRegistry::new();
    fs::register_all_with(&mut tools, files)?;
    seshat_tools_documents::register_documents(&mut tools, files)?;
    seshat_tools_calc::register(&mut tools)?;
    tools.register_typed(Grep::default().with_states(files.clone()))?;
    let first = Shell::detect();
    let second = if cfg!(windows) && first.kind == ShellKind::Posix {
        Shell::detect_powershell()
    } else {
        None
    };
    for shell in std::iter::once(first).chain(second) {
        let shell = Bash::new(shell).with_jobs(jobs.clone());
        tools.register_typed(match executor {
            Some(executor) => shell.with_executor(Arc::clone(executor)),
            None => shell,
        })?;
    }
    jobs.register(&mut tools)?;
    Ok(tools)
}

/// The policy of `options`: everything with `--auto`, else the file's `[permissions]`, else the default.
#[must_use]
pub fn policy(options: &Options) -> Policy {
    if options.auto {
        // `--auto` is the autonomous mode: the dangers are still asked about each time (phase 27).
        let permissions = config::Permissions {
            mode: config::PermissionMode::Auto,
            ..config::Permissions::default()
        };
        return permissions.policy();
    }
    options
        .config
        .permissions
        .as_ref()
        .map_or_else(Policy::default, config::Permissions::policy)
}

/// The agent of a run or a chat: the instructions, `tools`, the limits and the policy of `options`, `approver` and
/// `human` when someone can answer, and the context policy when `context` is set.
///
/// With a `human` the agent can ask the person questions (`ask_user_question` is registered) and, when there is no
/// `approver`, the calls the policy asks about go to the human too.
pub(crate) fn build_agent(
    options: &Options,
    model: Arc<dyn Model>,
    prepared: Prepared,
    approver: Option<Arc<dyn Approver>>,
    human: Option<Arc<dyn Human>>,
    context: bool,
) -> seshat_core_types::Result<Agent> {
    let fallback = approver.or_else(|| {
        human
            .clone()
            .map(|human| Arc::new(HumanApprover::new(human)) as Arc<dyn Approver>)
    });
    let approver = prepared.approver(fallback);
    let mut tools = prepared.tools;
    if human.is_some() {
        tools.register_typed(AskUserQuestion)?;
    }
    let mut builder = Agent::builder()
        .shared_model(model)
        .instructions(prepared.instructions)
        .tools(tools)
        .limits(Limits::default().with_max_turns(options.max_turns))
        .working_dir(&options.dir)
        .permissions(policy(options));
    if let Some(approver) = approver {
        builder = builder.shared_approver(approver);
    }
    if let Some(human) = human {
        builder = builder.shared_human(human);
    }
    if context {
        builder = builder.context(ContextPolicy::new(options.context));
    }
    builder.build()
}

/// What a new session of `options` keeps about itself: the folder, the provider and the model.
#[must_use]
pub fn session_metadata(options: &Options) -> serde_json::Map<String, serde_json::Value> {
    let mut metadata = serde_json::Map::new();
    metadata.insert("dir".to_owned(), serde_json::json!(options.dir.to_string_lossy()));
    metadata.insert(
        "provider".to_owned(),
        serde_json::json!(format!("{:?}", options.provider).to_lowercase()),
    );
    metadata.insert("model".to_owned(), serde_json::Value::String(options.model.clone()));
    metadata
}

/// Runs `options` with `model`, writing the answer to `out` and the rest to `err`; returns how it ended.
pub async fn run(
    options: &Options,
    model: Arc<dyn Model>,
    mut prepared: Prepared,
    answers: Answers,
    out: Sink,
    err: Sink,
    cancel: CancellationToken,
) -> Exit {
    let human = match answers {
        Answers::Ask(input) => {
            Some(Arc::new(LineHuman::new(Arc::new(Mutex::new(input)), Arc::clone(&err))) as Arc<dyn Human>)
        }
        Answers::Nobody => None,
    };
    prepared.recall(&options.prompt, &err).await;
    let agent = match build_agent(options, model, prepared, None, human, false) {
        Ok(agent) => agent,
        Err(error) => {
            let _ = writeln!(lock(&err), "seshat-rs: {}", error.message());
            return Exit::Failed;
        }
    };
    show(
        agent.stream(vec![Message::user(options.prompt.clone())], cancel),
        &out,
        &err,
    )
    .await
}

/// Prints a run as it streams: the answer on `out`, the tools, denials and a closing line on `err`.
pub(crate) async fn show(mut stream: AgentStream, out: &Sink, err: &Sink) -> Exit {
    let started = Instant::now();
    let mut exit = Exit::Failed;
    while let Some(event) = stream.next().await {
        match event {
            Ok(AgentEvent::Step(Event::TextDelta { text })) => {
                let mut out = lock(out);
                let _ = out.write_all(text.as_bytes());
                let _ = out.flush();
            }
            Ok(AgentEvent::Step(Event::ToolCallReady { name, input, .. })) => {
                let _ = writeln!(lock(err), "\n-> {name} {}", shown(&input.to_string()));
            }
            Ok(AgentEvent::Step(Event::ToolResult { content, is_error, .. })) => {
                let text: String = content
                    .iter()
                    .filter_map(|part| match part {
                        ToolResultContent::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let first = text.lines().next().unwrap_or("");
                let more = if text.lines().nth(1).is_some() { " [...]" } else { "" };
                let failed = if is_error { "error: " } else { "" };
                let _ = writeln!(lock(err), "<- {failed}{}{more}", shown(first));
            }
            Ok(AgentEvent::Denied { name, reason, .. }) => {
                let _ = writeln!(lock(err), "<- {name} denied: {reason}");
            }
            Ok(AgentEvent::Done(outcome)) => {
                let _ = writeln!(lock(out));
                let _ = writeln!(
                    lock(err),
                    "[{:?} after {} model calls, {} tokens in, {} out, {:.1} s{}]",
                    outcome.stop,
                    outcome.turns,
                    outcome.usage.total_input_tokens(),
                    outcome.usage.output_tokens,
                    started.elapsed().as_secs_f64(),
                    outcome
                        .error
                        .as_ref()
                        .map(|error| format!(": {error}"))
                        .unwrap_or_default()
                );
                exit = Exit::of(outcome.stop);
            }
            Ok(_) => {}
            Err(error) => {
                let _ = writeln!(lock(err), "\nseshat-rs: {}", error.message());
                exit = Exit::Failed;
            }
        }
    }
    exit
}

pub use seshat_model_api::codex::auth::FileTokenStore;

/// Signs in with a `ChatGPT` account: prints where to go and the code to type on `err`, waits, keeps the tokens.
pub async fn login(auth: &ChatGptAuth, store: &dyn TokenStore, err: &Sink, cancel: &CancellationToken) -> Exit {
    let code = match auth.start().await {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(lock(err), "seshat-rs: {}", error.message());
            return Exit::Failed;
        }
    };
    let _ = writeln!(
        lock(err),
        "Open {} and type this code: {}\n(the code lasts 15 minutes; Ctrl-C stops)",
        code.verification_url,
        code.user_code
    );
    let tokens = match auth.finish(&code, cancel).await {
        Ok(tokens) => tokens,
        Err(error) if error.kind() == seshat_core_types::ErrorKind::Cancelled => return Exit::Cancelled,
        Err(error) => {
            let _ = writeln!(lock(err), "seshat-rs: {}", error.message());
            return Exit::Failed;
        }
    };
    if let Err(error) = store.save(&tokens).await {
        let _ = writeln!(lock(err), "seshat-rs: {}", error.message());
        return Exit::Failed;
    }
    let _ = writeln!(lock(err), "Signed in. Use --provider chatgpt.");
    Exit::Finished
}
