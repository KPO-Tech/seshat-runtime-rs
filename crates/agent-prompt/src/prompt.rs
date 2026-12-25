//! Assembling the system prompt: the stable prefix and the dynamic suffix.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::Result;
use crate::template::render;

/// The most characters of project instructions that go into the prompt.
pub const MAX_PROJECT_INSTRUCTIONS: usize = 20_000;

/// What the agent is for here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// The agent works with the person on a project: its code, its files, its commands.
    #[default]
    Code,
    /// The general assistant: thinking, research, writing, documents.
    Chat,
    /// The data analyst: questions about the tables of a project, answered through the analysis engine (phase 33).
    Analyst,
}

/// Where the answer is shown, which decides how it is formatted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    /// A terminal: sober markdown, no large headings.
    #[default]
    Terminal,
    /// An app that renders markdown.
    Window,
}

/// The stage of the turn: a short overlay is added to the dynamic part for every stage but [`Stage::Default`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// The baseline: no overlay.
    #[default]
    Default,
    /// The model is expected to dispatch tool calls.
    ToolCall,
    /// Tool results are being sent back to the model.
    ToolResult,
    /// The loop asks the model to continue after a response that did not end.
    Continuation,
    /// Plan mode: describe the plan, change nothing.
    Plan,
}

/// What the host gives to [`build`]. Everything the prompt says about the machine comes from here: the crate reads no
/// clock, no environment and no file.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct PromptInput {
    /// What the agent is for.
    pub profile: Profile,
    /// Where the answer is shown.
    pub surface: Surface,
    /// The stage of this turn.
    pub stage: Stage,
    /// The names of the tools the model is given. They decide which lines of the texts are kept.
    pub tools: Vec<String>,
    /// The names of the tools that are deferred (found by `tool_search`).
    pub deferred_tools: Vec<String>,
    /// The most sub-agents that run at the same time, as the host enforces it: said in the delegation section.
    pub max_parallel_agents: usize,
    /// What each deferred tool is for, in one line, by name: the list the model reads says `name: summary` where one is given, so that a tool it
    /// has never loaded can still be recognised by what it does.
    pub deferred_summaries: BTreeMap<String, String>,
    /// The model that answers.
    pub model: String,
    /// Its provider.
    pub provider: String,
    /// The operating system (`windows`, `macos`, `linux`): it decides which shell commands make sense.
    pub platform: String,
    /// Today's date, as the host writes it.
    pub date: String,
    /// The folder the agent works in.
    pub working_directory: String,
    /// Other folders it may work in.
    pub additional_directories: Vec<String>,
    /// The block [`git_context`](crate::git_context) returns, if any.
    pub git_context: Option<String>,
    /// A ranked outline of the project (its files and what they define), made by the host for a session of code;
    /// shown in the code profile only.
    pub repo_map: Option<String>,
    /// The content of the project's instructions file (`SESHAT.md`, `AGENTS.md`), read by the host.
    pub project_instructions: Option<String>,
    /// The long-term memory recalled for this turn, bounded by the host.
    pub memory: Option<String>,
    /// A system prompt that replaces the stable part entirely.
    pub custom_system_prompt: Option<String>,
    /// A text added at the very end.
    pub append_system_prompt: Option<String>,
    /// Text that replaces the built-in overlay of a stage.
    pub stage_overrides: BTreeMap<Stage, String>,
    /// The person asked for answers that do not read like machine-written text (Settings, "Natural writing"): the
    /// writing style comes after how to answer, in the stable part (one prefix per choice, which changes rarely).
    pub natural_writing: bool,
    /// The components the app draws from a `seshat-ui` block, taught for these families (Settings, "Rich answers"); none
    /// when the person turned them off. In the stable part, after how to answer.
    pub rich_answers: Option<crate::RichFamilies>,
}

impl PromptInput {
    /// An input with nothing set: the code profile, a terminal, the default stage, no tools.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// The assembled prompt, in the two parts a provider's prompt cache cares about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    /// The stable prefix: the same bytes for the same profile, surface and tools, whatever the turn.
    pub stable: String,
    /// What changes from turn to turn: the runtime context, the guidance, the project instructions, the stage overlay,
    /// the memory.
    pub dynamic: String,
}

impl Prompt {
    /// The whole system prompt: the stable part, a blank line, the dynamic part.
    #[must_use]
    pub fn system(&self) -> String {
        join(&[self.stable.as_str(), self.dynamic.as_str()])
    }
}

fn join(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

macro_rules! text {
    ($name:literal) => {
        ($name, include_str!(concat!("../prompts/", $name, ".md")))
    };
}

/// The texts of the stable prefix, in order; the answering text and the role are picked by the input.
const PRINCIPLES: (&str, &str) = text!("principles");
const SITUATIONS: (&str, &str) = text!("situations");
const SITUATIONS_CHAT: (&str, &str) = text!("situations_chat");
const ENDING: (&str, &str) = text!("ending");
const VERIFYING: (&str, &str) = text!("verifying");
const VERIFYING_CHAT: (&str, &str) = text!("verifying_chat");
const VERIFYING_ANALYST: (&str, &str) = text!("verifying_analyst");
const SITUATIONS_ANALYST: (&str, &str) = text!("situations_analyst");
const ANALYSIS: (&str, &str) = text!("analysis");
const ASKING: (&str, &str) = text!("asking");
const PLANS: (&str, &str) = text!("plans");
const PLANS_CHAT: (&str, &str) = text!("plans_chat");
const RESEARCH: (&str, &str) = text!("research");
const DELEGATION: (&str, &str) = text!("delegation");
const DELEGATION_CHAT: (&str, &str) = text!("delegation_chat");
const LONG_JOBS: (&str, &str) = text!("long_jobs");
const PRESENTING: (&str, &str) = text!("presenting");
const BROWSER_PLAYWRIGHT: (&str, &str) = text!("browser_playwright");
const SAFETY: (&str, &str) = text!("safety");
const RUNTIME_CONTEXT: (&str, &str) = text!("runtime_context");
const RUNTIME_GUIDANCE: (&str, &str) = text!("runtime_guidance");
const WRITING_STYLE: (&str, &str) = text!("writing_style");

fn role(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::Code => text!("role_code"),
        Profile::Chat => text!("role_chat"),
        Profile::Analyst => text!("role_analyst"),
    }
}

/// What checking your work means for the profile: tests and builds for the code one, sources and the request for the chat one.
fn verifying(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::Code => VERIFYING,
        Profile::Chat => VERIFYING_CHAT,
        Profile::Analyst => VERIFYING_ANALYST,
    }
}

/// The situations table: the code profile's is built around the repository, the chat one's around documents and sources.
fn situations(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::Code => SITUATIONS,
        Profile::Chat => SITUATIONS_CHAT,
        Profile::Analyst => SITUATIONS_ANALYST,
    }
}

/// Plans and delegation: the code profile's are full, the chat one's shorter, for a conversation mostly of short questions.
fn plans(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::Code => PLANS,
        Profile::Chat | Profile::Analyst => PLANS_CHAT,
    }
}

fn delegation(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::Code => DELEGATION,
        Profile::Chat | Profile::Analyst => DELEGATION_CHAT,
    }
}

fn answering(surface: Surface) -> (&'static str, &'static str) {
    match surface {
        Surface::Terminal => text!("answering_terminal"),
        Surface::Window => text!("answering_window"),
    }
}

fn stage_text(stage: Stage) -> Option<(&'static str, &'static str)> {
    match stage {
        Stage::Default => None,
        Stage::ToolCall => Some(text!("stage_tool_call")),
        Stage::ToolResult => Some(text!("stage_tool_result")),
        Stage::Continuation => Some(text!("stage_continuation")),
        Stage::Plan => Some(text!("stage_plan")),
    }
}

/// Assembles the system prompt.
///
/// The stable prefix is a pure function of the profile, the surface, the sorted tool names, the rich answers and the
/// writing style: the same inputs give the same bytes, so a provider's prompt cache can hold it. A custom system prompt
/// replaces it.
///
/// # Errors
///
/// An [`Error`](crate::Error) if one of the crate's texts is malformed. That is a defect of this crate, caught by its
/// tests; it does not depend on the input.
pub fn build(input: &PromptInput) -> Result<Prompt> {
    let tools: BTreeSet<String> = input
        .tools
        .iter()
        .map(|name| name.trim().to_owned())
        .filter(|n| !n.is_empty())
        .collect();
    let none = BTreeMap::new();
    let part = |(name, text): (&'static str, &'static str)| render(name, text, &tools, &none);

    let stable = if let Some(custom) = &input.custom_system_prompt {
        custom.trim().to_owned()
    } else {
        // The analyst's contract (how an analysis goes) comes right after its situations table.
        let analysis = (input.profile == Profile::Analyst).then_some(ANALYSIS);
        let sections = [
            role(input.profile),
            PRINCIPLES,
            situations(input.profile),
            analysis.unwrap_or(("", "")),
            ENDING,
            verifying(input.profile),
            ASKING,
            plans(input.profile),
            RESEARCH,
            delegation(input.profile),
            LONG_JOBS,
            PRESENTING,
            BROWSER_PLAYWRIGHT,
            SAFETY,
            answering(input.surface),
        ];
        let mut rendered = sections.into_iter().map(part).collect::<Result<Vec<_>>>()?;
        // The number of agents the host lets run at once (six when the host did not say). The stable sections have no template variables, so
        // the delegation text carries a marker that is replaced here.
        let agents = if input.max_parallel_agents == 0 {
            6
        } else {
            input.max_parallel_agents
        };
        for text in &mut rendered {
            if text.contains("@@max_agents@@") {
                *text = text.replace("@@max_agents@@", &agents.to_string());
            }
        }
        // Taken as written: its `{{name}}` placeholders are the app's, not the template's.
        if let Some(families) = input.rich_answers {
            rendered.push(crate::rich_answers_block(families));
        }
        if input.natural_writing {
            rendered.push(part(WRITING_STYLE)?);
        }
        join(&rendered.iter().map(String::as_str).collect::<Vec<_>>())
    };

    let dynamic = if input.custom_system_prompt.is_some() {
        input.append_system_prompt.clone().unwrap_or_default().trim().to_owned()
    } else {
        dynamic(input, &tools)?
    };
    Ok(Prompt { stable, dynamic })
}

fn dynamic(input: &PromptInput, tools: &BTreeSet<String>) -> Result<String> {
    let values = runtime_values(input, tools);
    let context = render(RUNTIME_CONTEXT.0, RUNTIME_CONTEXT.1, tools, &values)?;
    let guidance = render(RUNTIME_GUIDANCE.0, RUNTIME_GUIDANCE.1, tools, &values)?;
    let repo = match input.repo_map.as_deref().map(str::trim) {
        Some(map) if !map.is_empty() && input.profile == Profile::Code => {
            let wider = if tools.contains("repo_map") {
                "

`repo_map` gives a wider map, or one centred on files or names."
            } else {
                ""
            };
            format!(
                "# Repository map

{map}{wider}"
            )
        }
        _ => String::new(),
    };
    let project = input
        .project_instructions
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| format!("# Project instructions\n\n{}", bounded(text)))
        .unwrap_or_default();
    let stage = match input
        .stage_overrides
        .get(&input.stage)
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
    {
        Some(overridden) => overridden.to_owned(),
        None => match stage_text(input.stage) {
            Some((name, text)) => render(name, text, tools, &values)?,
            None => String::new(),
        },
    };
    let memory = input
        .memory
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| format!("# Memory context\n\n{text}"))
        .unwrap_or_default();
    let append = input.append_system_prompt.clone().unwrap_or_default();
    Ok(join(&[&context, &repo, &guidance, &project, &stage, &memory, &append]))
}

/// The values the runtime texts use. A value the host left empty reads `unknown` (or `none`), never a blank.
fn runtime_values(input: &PromptInput, tools: &BTreeSet<String>) -> BTreeMap<&'static str, String> {
    let known = |value: &str| {
        let value = value.trim();
        if value.is_empty() {
            "unknown".to_owned()
        } else {
            value.to_owned()
        }
    };
    let list = |items: &[String], separator: &str, empty: &str| {
        let items: Vec<&str> = items
            .iter()
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
            .collect();
        if items.is_empty() {
            empty.to_owned()
        } else {
            items.join(separator)
        }
    };
    let mut deferred: Vec<String> = input.deferred_tools.clone();
    deferred.sort();
    deferred.dedup();
    // The tools callable now: a deferred one is listed apart until `tool_search` loads it.
    let names: Vec<String> = tools.iter().filter(|name| !deferred.contains(name)).cloned().collect();
    let mut values = BTreeMap::new();
    values.insert("date", known(&input.date));
    values.insert("platform", known(&input.platform));
    values.insert("working_directory", known(&input.working_directory));
    values.insert(
        "additional_working_directories",
        list(&input.additional_directories, ", ", "none"),
    );
    values.insert("model", known(&input.model));
    values.insert("provider", known(&input.provider));
    values.insert("available_tools", list(&names, ", ", "none"));
    values.insert("tool_count", names.len().to_string());
    let described: Vec<String> = deferred
        .iter()
        .map(|name| {
            match input
                .deferred_summaries
                .get(name)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                Some(summary) => format!("{name}: {summary}"),
                None => name.clone(),
            }
        })
        .collect();
    values.insert("available_deferred_tools", list(&described, "\n", "none"));
    values.insert(
        "git_context",
        input.git_context.clone().unwrap_or_default().trim().to_owned(),
    );
    values
}

/// The project instructions, cut at [`MAX_PROJECT_INSTRUCTIONS`] characters with a note when they are longer.
fn bounded(text: &str) -> String {
    match text.char_indices().nth(MAX_PROJECT_INSTRUCTIONS) {
        None => text.to_owned(),
        Some((cut, _)) => format!(
            "{}\n\n[The project instructions were cut here: only the first {MAX_PROJECT_INSTRUCTIONS} characters are shown.]",
            text[..cut].trim_end()
        ),
    }
}
