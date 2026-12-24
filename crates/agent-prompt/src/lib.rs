//! The system prompt of the Seshat agent library.
//!
//! The prompt is **texts kept as files** (`prompts/`), put together by [`build`]:
//!
//! - **Lines gated by the tools.** A line block `<!-- if read_file edit_file -->` ... `<!-- end -->` is kept only when
//!   those tools are in [`PromptInput::tools`], so the prompt never tells the model to use a tool it was not given, and
//!   the sections for the tools that come later appear by themselves when those tools are registered.
//! - **A stable prefix and a dynamic suffix.** [`Prompt::stable`] is the same bytes for the same profile, surface and
//!   tools; [`Prompt::dynamic`] carries what changes from turn to turn (runtime context, project instructions, the stage
//!   overlay, memory). A provider's prompt cache can hold the first.
//! - **A profile and a surface.** [`Profile::Code`], [`Profile::Chat`] or [`Profile::Analyst`] for what the agent is for, [`Surface::Terminal`]
//!   or [`Surface::Window`] for how the answer is formatted.
//!
//! The crate reads no clock, no environment and no file: the host passes the date, the platform and the project
//! instructions. [`git_context`] is the one function that runs a program (`git`, with arguments, bounded in time).
//!
//! ```
//! use seshat_agent_prompt::{build, Profile, PromptInput, Surface};
//!
//! # fn main() -> seshat_agent_prompt::Result<()> {
//! let mut input = PromptInput::new();
//! input.profile = Profile::Code;
//! input.surface = Surface::Window;
//! input.tools = ["read_file", "edit_file", "bash"].map(String::from).to_vec();
//! input.working_directory = "/work/app".to_owned();
//! let prompt = build(&input)?;
//! assert!(prompt.stable.contains("`read_file` first, then `edit_file`"));
//! assert!(!prompt.stable.contains("ask_user_question"), "not given, so not mentioned");
//! assert!(prompt.dynamic.contains("working_directory: /work/app"));
//! # Ok(())
//! # }
//! ```

mod error;
mod git;
mod prompt;
mod rich;
mod template;

pub use error::{Error, Result};
pub use git::git_context;
pub use prompt::{MAX_PROJECT_INSTRUCTIONS, Profile, Prompt, PromptInput, Stage, Surface, build};
pub use rich::{RichFamilies, rich_answers_block, rich_family_words};

#[cfg(test)]
mod tests;
