//! Core types of the Seshat agent library.
//!
//! This crate holds the plain data every other crate shares: messages and their content, tool definitions, usage,
//! stream events and errors. It does no I/O and depends on nothing else in the workspace.

pub mod content;
pub mod error;
pub mod event;
pub mod message;
pub mod pricing;
pub mod tool;
pub mod usage;

pub use content::{ContentBlock, ImageSource, ToolResultContent, ToolUseId};
pub use error::{Error, ErrorKind, Result};
pub use event::Event;
pub use message::{Message, Role, ToolResult, ToolUse};
pub use pricing::{Cost, Price, PriceTable};
pub use tool::ToolSpec;
pub use usage::{StopReason, Usage};
