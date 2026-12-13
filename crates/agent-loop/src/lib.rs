//! The agent loop of the Seshat agent library: an [`Agent`] calls its model, runs the tools the model asks for,
//! sends the results back and repeats, until the model is done or a [`Limits`] is reached. Everything streams as
//! [`AgentEvent`]s.
//!
//! ```
//! use seshat_agent_loop::{Agent, Stop};
//! use seshat_core_types::Message;
//! use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
//!
//! # tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
//! let agent = Agent::builder()
//!     .model(ScriptedModel::new([Turn::text("Hello!")]))
//!     .instructions("Be brief.")
//!     .build()
//!     .unwrap();
//! let outcome = agent.run(vec![Message::user("Hi")], CancellationToken::new()).await.unwrap();
//! assert_eq!(outcome.stop, Stop::Finished);
//! assert_eq!(outcome.messages[0].text(), "Hello!");
//! # });
//! ```

mod agent;
pub mod approval;
pub mod authority;
pub mod context;
pub mod danger;
pub mod hooks;
pub mod permissions;
mod repair;
mod run;
pub mod session;

pub use agent::{Agent, AgentBuilder, Limits};
pub use repair::{INTERRUPTED, repair_transcript};
pub use run::{
    AgentEvent, AgentOutcome, AgentStream, CANCELLED_WHILE_RUNNING, HOST_NOTE, NOT_RUN_BUDGET, NOT_RUN_CANCELLED,
    REPEATS_STOP, REPEATS_WARN, Stop, is_host_note,
};
