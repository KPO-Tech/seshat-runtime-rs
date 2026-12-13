//! What the agent asks the person, and what comes back.

use serde_json::Value;
use seshat_core_types::ToolUseId;

/// One choice of a [`Question`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuestionOption {
    /// The text of the choice, which is also what comes back when it is picked.
    pub label: String,
    /// What picking it means.
    pub description: String,
    /// Something to show beside it (a snippet, a mock-up), shown to the person and given back to the model with the answer.
    pub preview: Option<String>,
}

impl QuestionOption {
    /// A choice with a label and a description.
    #[must_use]
    pub fn new(label: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: description.into(),
            preview: None,
        }
    }

    /// The same choice with a preview.
    #[must_use]
    pub fn with_preview(mut self, preview: impl Into<String>) -> Self {
        self.preview = Some(preview.into());
        self
    }
}

/// A question with choices. The person may also answer in their own words: every question allows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Question {
    /// A short label for it (a chip or a tab).
    pub header: String,
    /// The question.
    pub question: String,
    /// The choices.
    pub options: Vec<QuestionOption>,
    /// Whether several choices may be picked.
    pub multi_select: bool,
    /// What answering it authorizes, when it is a permission the program asks for itself. An interface may then draw it
    /// as one; `question` and `options` say the same in words, for an interface that draws questions only. The model's
    /// own questions never carry one.
    pub authorization: Option<Authorization>,
}

impl Question {
    /// A single-choice question.
    #[must_use]
    pub fn new(header: impl Into<String>, question: impl Into<String>, options: Vec<QuestionOption>) -> Self {
        Self {
            header: header.into(),
            question: question.into(),
            options,
            multi_select: false,
            authorization: None,
        }
    }

    /// The same question, several choices allowed.
    #[must_use]
    pub fn multi_select(mut self) -> Self {
        self.multi_select = true;
        self
    }

    /// The same question, as the permission it asks for. Its choices must be in the order [`Authorization`] says.
    #[must_use]
    pub fn authorizing(mut self, authorization: Authorization) -> Self {
        self.authorization = Some(authorization);
        self
    }
}

/// A place a permission is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AskedPlace {
    /// The path, as the person writes it.
    pub path: String,
    /// Whether changing it is asked, beside reading it.
    pub write: bool,
}

impl AskedPlace {
    /// `path`, to read, or to read and change when `write`.
    #[must_use]
    pub fn new(path: impl Into<String>, write: bool) -> Self {
        Self {
            path: path.into(),
            write,
        }
    }
}

/// What a permission asked of the person is about. Each kind says what its question's choices are, in order, so that an
/// interface can word them itself and answer with the label of the one picked.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Authorization {
    /// Places kept out of reach until now. Choices: for this turn, for this conversation, no.
    Places {
        /// The places.
        places: Vec<AskedPlace>,
        /// Why, in the agent's words; `None` when a tool needed them to go on.
        reason: Option<String>,
        /// Whether one of them, once changed, runs later and outside the sandbox (a Git hook, an instruction file).
        runs_later: bool,
        /// Whether the commands of every conversation may write in them while it lasts.
        shared: bool,
    },
    /// One command run outside the sandbox. Choices: once, no.
    OutsideSandbox {
        /// The whole command.
        script: String,
        /// The shell it is written for.
        shell: String,
        /// Why, in the agent's words.
        reason: String,
    },
    /// Code run once in the browser's server, outside the sandbox. Choices: once, no.
    BrowserCode {
        /// The whole code.
        code: String,
        /// Why, in the agent's words.
        reason: String,
    },
    /// A card of a project's board marked done, which is the person's to say. Choices: yes, no.
    CardDone {
        /// The card's title.
        title: String,
        /// Why the agent says it is done.
        reason: String,
    },
    /// A milestone of a project's board declared reached, which is the person's to say. Choices: yes, no.
    MilestoneReached {
        /// The milestone's title.
        title: String,
        /// Why the agent says it is reached.
        reason: String,
    },
}

/// A call the policy asks the person about: what [`Ask::Approval`] carries.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ApprovalAsk {
    /// The call.
    pub tool_use_id: ToolUseId,
    /// The tool it names.
    pub tool: String,
    /// Its arguments.
    pub input: Value,
    /// Why the policy asks.
    pub reason: String,
    /// Asked every time: a danger, for which "always" is not offered and would not be kept.
    pub each: bool,
}

impl ApprovalAsk {
    /// An approval of `tool` with `input`, asked because of `reason`.
    #[must_use]
    pub fn new(tool_use_id: ToolUseId, tool: impl Into<String>, input: Value, reason: impl Into<String>) -> Self {
        Self {
            tool_use_id,
            tool: tool.into(),
            input,
            reason: reason.into(),
            each: false,
        }
    }

    /// Marks the call as one that is asked about every time: the interface does not offer "always".
    #[must_use]
    pub fn asked_each(mut self) -> Self {
        self.each = true;
        self
    }
}

/// Something the agent needs from the person.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Ask {
    /// The model's questions, to be answered together: [`Answer::Replies`] has one [`Reply`] per question, in order.
    Questions(Vec<Question>),
    /// A call the policy wants approved: [`Answer::Decision`].
    Approval(ApprovalAsk),
}

/// The person's answer to one [`Question`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reply {
    /// The labels of the choices picked (more than one only for a multi-select question).
    pub selected: Vec<String>,
    /// What the person wrote in their own words, in place of or beside the choices.
    pub custom: Option<String>,
}

impl Reply {
    /// An answer made of choices.
    #[must_use]
    pub fn selected<I, S>(labels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            selected: labels.into_iter().map(Into::into).collect(),
            custom: None,
        }
    }

    /// An answer in the person's own words.
    #[must_use]
    pub fn custom(text: impl Into<String>) -> Self {
        Self {
            selected: Vec::new(),
            custom: Some(text.into()),
        }
    }
}

/// The answer to an [`Ask::Approval`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decision {
    /// Run this call.
    Once,
    /// Run this call, and the later ones of this tool the policy would ask about, for the rest of the run.
    Always,
    /// Do not run it; `reason` is told to the model.
    Deny {
        /// Why.
        reason: String,
    },
}

impl Decision {
    /// A denial with `reason`.
    #[must_use]
    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny { reason: reason.into() }
    }
}

/// What comes back from the person.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Answer {
    /// The replies to [`Ask::Questions`], one per question, in order.
    Replies(Vec<Reply>),
    /// The decision on an [`Ask::Approval`].
    Decision(Decision),
    /// The person did not answer: they dismissed it, nobody is there, or the interface is gone. The agent goes on
    /// without the answer and tells the model so.
    Cancelled,
    /// No answer now, but the questions were passed on and the answer will come another way (a woken role's questions,
    /// sent to the person in its team's journal): `note` tells the model how.
    Later {
        /// What the model is told.
        note: String,
    },
}
