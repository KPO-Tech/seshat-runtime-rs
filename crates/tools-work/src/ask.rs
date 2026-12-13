//! `ask_user_question`: the model asks the person multiple-choice questions.
//!
//! The person is reached through the [`Human`] the agent put in the call's context. The tool asks all its questions in
//! one [`Ask::Questions`] and gives the answers back to the model as text. Whatever goes wrong (no one to ask, a bad
//! call, a person who does not answer, a cancelled run) is an error result the model reads, never a hang or a panic.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use seshat_core_human::{Answer, Ask, Human, Question, QuestionOption, Reply};

use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// The name the model calls the tool by.
pub const NAME: &str = "ask_user_question";

/// The most questions one call may ask.
pub const MAX_QUESTIONS: usize = 4;
/// The fewest options a question has.
pub const MIN_OPTIONS: usize = 2;
/// The most options a question has.
pub const MAX_OPTIONS: usize = 10;

const DESCRIPTION: &str = "Asks the user multiple choice questions: to clarify something ambiguous, to learn a preference, to get a decision you cannot settle from evidence, or because the user asked you to question them first (to frame a research subject, a project): use this tool then, not plain text.

It is for real clarification and decision points. It is not for narration, status updates, \"should I continue?\", approval of a plan (the plan tool does that), or a fact you could check in the project or a reliable source.

Ask the minimum that unblocks the work: one focused question rather than a survey, unless batching helps. Keep each question concrete and each option a real decision the user understands (2 to 10 options); use `multiSelect: true` only when several answers are useful; put the recommended option first and suffix its label with \"(Recommended)\"; do not add an \"Other\" option, the user can always answer in their own words.";

/// Arguments of `ask_user_question`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskUserQuestionArgs {
    /// The questions to ask, one to four.
    pub questions: Vec<QuestionArg>,
}

/// One question.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct QuestionArg {
    /// The question, complete and ending with a question mark.
    pub question: String,
    /// A very short label for it (at most twelve characters), shown as a chip.
    #[serde(default)]
    pub header: String,
    /// Two to ten choices.
    pub options: Vec<OptionArg>,
    /// Whether several choices may be picked.
    #[serde(default, rename = "multiSelect")]
    pub multi_select: bool,
}

/// One choice of a question.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionArg {
    /// The text of the choice, a few words.
    pub label: String,
    /// What picking it means.
    #[serde(default)]
    pub description: String,
    /// Something to show beside the choice (a snippet, a layout), given back to you with the answer.
    #[serde(default)]
    pub preview: Option<String>,
}

/// The `ask_user_question` tool. Register it only when someone can answer: a run with no [`Human`] in its context
/// answers the model that there is no one to ask.
#[derive(Clone, Copy, Debug, Default)]
pub struct AskUserQuestion;

impl TypedTool for AskUserQuestion {
    type Args = AskUserQuestionArgs;

    fn name(&self) -> &'static str {
        NAME
    }

    fn description(&self) -> &'static str {
        DESCRIPTION
    }

    /// Asking changes nothing, so it needs no approval.
    fn read_only(&self) -> bool {
        true
    }

    async fn run(&self, args: AskUserQuestionArgs, ctx: &ToolContext) -> ToolOutput {
        let questions = match validate(args) {
            Ok(questions) => questions,
            Err(message) => return ToolOutput::error(message),
        };
        let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
            return ToolOutput::error(
                "there is no one to ask in this session: continue on your own or say what you need",
            );
        };
        let ask = Ask::Questions(questions.clone());
        let answer = tokio::select! {
            answer = human.ask(&ask) => answer,
            () = ctx.cancel.cancelled() => return ToolOutput::error("the run was cancelled before the user answered"),
        };
        match answer {
            Answer::Replies(replies) if replies.len() == questions.len() => {
                ToolOutput::text(told(&questions, &replies))
            }
            Answer::Replies(_) => ToolOutput::error("the answers do not match the questions asked"),
            Answer::Cancelled => ToolOutput::error(
                "the user did not answer (dismissed the questions or is not available): continue without the answers, or say what you need",
            ),
            Answer::Later { note } => ToolOutput::text(note),
            _ => ToolOutput::error("the answer to the questions was not one the tool understands"),
        }
    }
}

/// The questions as the person is asked them, or what is wrong with the call.
fn validate(args: AskUserQuestionArgs) -> Result<Vec<Question>, String> {
    if args.questions.is_empty() {
        return Err("at least one question is required".to_owned());
    }
    if args.questions.len() > MAX_QUESTIONS {
        return Err(format!("at most {MAX_QUESTIONS} questions are allowed in one call"));
    }
    let mut seen = HashSet::new();
    let mut questions = Vec::with_capacity(args.questions.len());
    for raw in args.questions {
        let text = raw.question.trim();
        if text.is_empty() {
            return Err("every question needs its text".to_owned());
        }
        if !seen.insert(text.to_owned()) {
            return Err(format!("the question `{text}` is asked twice"));
        }
        if raw.options.len() < MIN_OPTIONS {
            return Err(format!("the question `{text}` needs at least {MIN_OPTIONS} options"));
        }
        if raw.options.len() > MAX_OPTIONS {
            return Err(format!("the question `{text}` has more than {MAX_OPTIONS} options"));
        }
        let mut labels = HashSet::new();
        let mut options = Vec::with_capacity(raw.options.len());
        for option in raw.options {
            let label = option.label.trim();
            if label.is_empty() {
                return Err(format!("an option of `{text}` has no label"));
            }
            if !labels.insert(label.to_owned()) {
                return Err(format!("the question `{text}` has the option `{label}` twice"));
            }
            let mut built = QuestionOption::new(label, option.description.trim());
            if let Some(preview) = option.preview.filter(|p| !p.trim().is_empty()) {
                built = built.with_preview(preview);
            }
            options.push(built);
        }
        let mut question = Question::new(raw.header.trim(), text, options);
        if raw.multi_select {
            question = question.multi_select();
        }
        questions.push(question);
    }
    Ok(questions)
}

/// What the person answered, as the model reads it.
fn told(questions: &[Question], replies: &[Reply]) -> String {
    let mut out = String::from("User answered your questions:\n\n");
    for (question, reply) in questions.iter().zip(replies) {
        let (labels, preview) = known_labels(question, reply);
        let mut parts = labels;
        let custom = reply.custom.as_deref().map(str::trim).filter(|text| !text.is_empty());
        let answer = match (parts.is_empty(), custom) {
            (true, None) => "(no answer)".to_owned(),
            (true, Some(text)) => text.to_owned(),
            (false, None) => parts.join(", "),
            (false, Some(text)) => {
                parts.push(format!("and in their own words: {text}"));
                parts.join("; ")
            }
        };
        let _ = writeln!(out, "Q: {}\nA: {answer}", question.question);
        if let Some(preview) = preview {
            let _ = writeln!(out, "Preview: {preview}");
        }
        out.push('\n');
    }
    out
}

/// The labels picked (a pick that is not one of the options is kept as it was written), and the preview of the first
/// picked option that has one. Several picks on a single-choice question keep the first.
fn known_labels(question: &Question, reply: &Reply) -> (Vec<String>, Option<String>) {
    let mut labels = Vec::new();
    let mut preview = None;
    for picked in &reply.selected {
        if !question.multi_select && !labels.is_empty() {
            break;
        }
        let picked = picked.trim();
        match question.options.iter().find(|option| option.label == picked) {
            Some(option) => {
                labels.push(option.label.clone());
                if preview.is_none() {
                    preview.clone_from(&option.preview);
                }
            }
            None if !picked.is_empty() => labels.push(picked.to_owned()),
            None => {}
        }
    }
    labels.sort();
    (labels, preview)
}
