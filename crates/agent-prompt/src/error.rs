//! What can go wrong assembling a prompt. All of it is a defect of a text file or of the host's input, never of the
//! model or the machine, so each case names the text it came from.

/// An error of this crate.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A text uses `{{name}}` and no value was given for it.
    #[error("the text `{text}` uses `{{{{{name}}}}}` and no value was given for it")]
    MissingVariable {
        /// The text file it is in.
        text: &'static str,
        /// The placeholder's name.
        name: String,
    },
    /// A text has a line `<!-- ... -->` that is not `if`, `if-any` or `end`, or whose `if` names no tool.
    #[error("the text `{text}` has a bad directive: `{line}`")]
    BadDirective {
        /// The text file it is in.
        text: &'static str,
        /// The line.
        line: String,
    },
    /// A text has an `if` without its `end`, or an `end` without its `if`.
    #[error("the text `{text}` has an `if` and an `end` that do not match")]
    UnbalancedDirective {
        /// The text file it is in.
        text: &'static str,
    },
}

/// The result of an operation of this crate.
pub type Result<T> = std::result::Result<T, Error>;
