//! Skills of the Seshat agent library: folders holding a `SKILL.md` (a short header, then instructions), found with
//! [`SkillSet::discover`], listed to the model with [`SkillSet::catalog`], and started on demand with the `skill`
//! tool of a [`SkillSession`].
//!
//! A started skill's `allowed-tools` run without asking: give the agent [`SkillSession::approver`]. They only spare a
//! question; a deny rule or a read-only policy still wins.
//!
//! ```no_run
//! use std::sync::Arc;
//! use seshat_agent_skills::{SkillSession, SkillSet};
//!
//! let (skills, problems) = SkillSet::discover(&["./skills"]);
//! for problem in &problems {
//!     eprintln!("skipped {problem}");
//! }
//! let session = SkillSession::new(Arc::new(skills));
//! let instructions = format!("You help with this project.\n\n{}", session.skills().catalog());
//! // Agent::builder().instructions(instructions).tools(/* yours, plus session.tool() */)
//! //     .approver(session.approver(None))...
//! # let _ = instructions;
//! ```

mod header;
mod session;
mod set;

pub use session::{SKILL_TOOL, SkillApprover, SkillSession, rule};
pub use set::{Problem, SKILL_FILE, Skill, SkillSet};
