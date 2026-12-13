//! The person at the other end of an agent run, as one interface.
//!
//! An agent needs the person for two things: to answer a **question** the model asks (`ask_user_question`), and to
//! **approve** a call the policy is unsure about. Both go through [`Human`], which a host implements once: a card in a
//! window, a prompt in a terminal, nothing at all ([`Unattended`]).
//!
//! ```
//! use seshat_core_human::{Answer, Ask, Human, Question, QuestionOption, Reply, ScriptedHuman};
//!
//! # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
//! let person = ScriptedHuman::new([Answer::Replies(vec![Reply::selected(["Rust"])])]);
//! let ask = Ask::Questions(vec![Question::new(
//!     "Language",
//!     "Which language?",
//!     vec![QuestionOption::new("Rust", "fast"), QuestionOption::new("Go", "simple")],
//! )]);
//! assert_eq!(person.ask(&ask).await, Answer::Replies(vec![Reply::selected(["Rust"])]));
//! # });
//! ```

mod ask;
mod human;

pub use ask::{Answer, ApprovalAsk, Ask, AskedPlace, Authorization, Decision, Question, QuestionOption, Reply};
pub use human::{ChannelHuman, Human, HumanFuture, PendingAsk, ScriptedHuman, Unattended, human_channel};
