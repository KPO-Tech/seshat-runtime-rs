//! Keeping requests within a token budget: estimates, trimming old tool results, and compaction (the older part of
//! the conversation replaced by a summary the model writes).
//!
//! ```
//! use seshat_agent_loop::context::{ContextPolicy, estimate_tokens};
//! use seshat_core_types::Message;
//!
//! assert_eq!(estimate_tokens(&Message::user("x".repeat(400))), 100 + 4);
//! let policy = ContextPolicy::new(100_000);
//! assert_eq!(policy.keep_recent, 6);
//! ```

use std::fmt::Write as _;
use std::sync::Arc;

use seshat_core_types::{ContentBlock, Error, ErrorKind, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, Model, ModelOptions, ModelRequest, Reasoning, complete};

/// Tokens counted for one image.
const IMAGE_TOKENS: u64 = 1_600;
/// Tokens counted for the frame of each message.
const MESSAGE_TOKENS: u64 = 4;
/// How much of a tool call and of a tool result the summarizer is shown.
const SUMMARY_INPUT_CHARS: usize = 300;
const SUMMARY_RESULT_CHARS: usize = 600;

/// The end of the marker a trimmed tool result carries.
const TRIMMED_SUFFIX: &str = " characters trimmed]";

/// The instructions of the summary call (the Go runtime's handoff instructions).
pub const SUMMARY_INSTRUCTIONS: &str =
    "You are writing a handoff for another model that will carry on this work with only \
your summary and the last few messages. It cannot see anything you leave out. Write, in this order:

1. What the user asked for: the goal, and any change of direction since.
2. Decisions made, and the reason for each.
3. What has been done: files changed, commands run, results that still matter.
4. Where things stand now, and what remains, as concrete next steps.
5. Facts to keep exactly: paths, names, ids, numbers, error messages, URLs.
6. The user's preferences and constraints.

Keep it short. Say each thing once: merge repetitions, and keep the latest state of anything that changed. An idea that was tried and dropped, or a decision that was reversed, gets one short line (what, and why it was left) and is not developed. Leave out what the next model does not need: pleasantries, steps that led nowhere, raw output (keep only what it showed). Do not invent anything that is not in the conversation.";

/// Older tool results are cut to this many characters when a conversation is shrunk without a model.
const EMERGENCY_RESULT_CHARS: usize = 200;

/// What stands in for the part of a conversation dropped without a summary.
pub const EMERGENCY_MARKER: &str = "[The earlier part of this conversation was removed to fit the model, because it could not be summarized. Facts from it may be missing: ask the user if something you need is not in the messages below.]";

/// The percents of the size of the summary request that the next attempt aims at after the model said it was too long.
pub(crate) const SUMMARY_SHRINK_STEPS: [u64; 4] = [100, 70, 50, 35];

/// The first line of the message that replaces the summarized part.
pub const SUMMARY_HEADER: &str = "[Summary of the earlier conversation]";

/// The heading, inside a summary or a marker, of the person's latest request kept word for word. A summary written by a model
/// can drop or bend the request, and a part dropped without a model drops it whole: a real run under a small budget lost its task
/// that way and asked the person what to do. The request is therefore never left to the summary.
pub const REQUEST_HEADER: &str = "[The person's last request, word for word]";

/// The longest request kept word for word, in characters.
const PINNED_REQUEST_CHARS: usize = 8_000;

/// How a run keeps its requests within a budget.
#[derive(Clone)]
#[non_exhaustive]
pub struct ContextPolicy {
    /// The most tokens a request may hold (estimated): the model's window minus room for its answer.
    pub budget: u64,
    /// The share of the budget at which trimming, then compaction, starts.
    pub compact_at: f64,
    /// The last messages always kept as they are.
    pub keep_recent: usize,
    /// Older tool results are cut to this many characters.
    pub trimmed_result_chars: usize,
    /// The token limit of the summary.
    pub summary_max_tokens: u32,
    /// The model that writes summaries; `None` uses the agent's model.
    pub summary_model: Option<Arc<dyn Model>>,
}

impl std::fmt::Debug for ContextPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextPolicy")
            .field("budget", &self.budget)
            .field("compact_at", &self.compact_at)
            .field("keep_recent", &self.keep_recent)
            .field("trimmed_result_chars", &self.trimmed_result_chars)
            .field("summary_max_tokens", &self.summary_max_tokens)
            .field("summary_model", &self.summary_model.as_ref().map(|_| "set"))
            .finish()
    }
}

impl ContextPolicy {
    /// A policy for requests of at most `budget` tokens, with the defaults: work starts at 80 %, the last 6 messages
    /// are kept, older tool results are cut to 2 000 characters, summaries take at most 2 000 tokens.
    #[must_use]
    pub fn new(budget: u64) -> Self {
        Self {
            budget,
            compact_at: 0.8,
            keep_recent: 6,
            trimmed_result_chars: 2_000,
            summary_max_tokens: 2_000,
            summary_model: None,
        }
    }

    /// The tokens above which a request is worked on.
    #[must_use]
    pub fn threshold(&self) -> u64 {
        // The budget is far below 2^52, so the round trip through f64 is exact enough for a threshold.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let threshold = (self.budget as f64 * self.compact_at.clamp(0.0, 1.0)) as u64;
        threshold
    }
}

fn chars_to_tokens(chars: usize) -> u64 {
    u64::try_from(chars.div_ceil(4)).unwrap_or(u64::MAX)
}

/// The estimated tokens of `message`.
#[must_use]
pub fn estimate_tokens(message: &Message) -> u64 {
    message
        .content
        .iter()
        .map(block_tokens)
        .fold(MESSAGE_TOKENS, u64::saturating_add)
}

fn block_tokens(block: &ContentBlock) -> u64 {
    match block {
        ContentBlock::Text { text } => chars_to_tokens(text.len()),
        ContentBlock::Thinking { thinking, .. } => chars_to_tokens(thinking.len()),
        ContentBlock::Image { .. } => IMAGE_TOKENS,
        ContentBlock::ToolUse { name, input, .. } => chars_to_tokens(name.len() + input.to_string().len()),
        ContentBlock::ToolResult { content, .. } => content
            .iter()
            .map(|part| match part {
                ToolResultContent::Text { text } => chars_to_tokens(text.len()),
                _ => IMAGE_TOKENS,
            })
            .sum(),
        _ => 0,
    }
}

/// The estimated tokens of a whole request: system prompt, tool specs and messages.
#[must_use]
pub fn estimate_request(request: &ModelRequest) -> u64 {
    let system = request
        .system
        .as_ref()
        .map_or(0, |system| chars_to_tokens(system.len()));
    let tools: u64 = request
        .tools
        .iter()
        .map(|tool| chars_to_tokens(tool.name.len() + tool.description.len() + tool.input_schema.to_string().len()))
        .sum();
    request
        .messages
        .iter()
        .map(estimate_tokens)
        .fold(system.saturating_add(tools), u64::saturating_add)
}

/// Cuts the tool results of `messages[..end]` to `max_chars` characters; returns how many were cut.
pub(crate) fn trim_tool_results(messages: &mut [Message], end: usize, max_chars: usize) -> usize {
    let mut trimmed = 0;
    let end = end.min(messages.len());
    for message in &mut messages[..end] {
        for block in &mut message.content {
            let ContentBlock::ToolResult { content, .. } = block else {
                continue;
            };
            for part in content {
                // A result already cut carries its marker, which makes it longer than `max_chars`: leave it.
                if let ToolResultContent::Text { text } = part
                    && !text.ends_with(TRIMMED_SUFFIX)
                    && let Some((cut, _)) = text.char_indices().nth(max_chars)
                {
                    let dropped = text.len() - cut;
                    text.truncate(cut);
                    let _ = write!(text, "\n[... {dropped}{TRIMMED_SUFFIX}");
                    trimmed += 1;
                }
            }
        }
    }
    trimmed
}

/// Where to cut so that `messages[cut..]` keeps at least `keep` messages and starts with an assistant message: no
/// kept tool result loses its call, and the summary (a user message) is followed by an assistant one. `None` when
/// there is nothing older to summarize.
pub(crate) fn cut_point(messages: &[Message], keep: usize) -> Option<usize> {
    let latest = messages.len().saturating_sub(keep.max(1));
    (1..=latest)
        .rev()
        .find(|&index| messages[index].role == Role::Assistant)
}

/// The text the summarizer reads: each message with its role, tool calls and results shortened.
pub(crate) fn render(messages: &[Message]) -> String {
    let mut out = String::new();
    for message in messages {
        let role = if message.role == Role::User {
            "User"
        } else {
            "Assistant"
        };
        for block in &message.content {
            match block {
                ContentBlock::Text { text } => {
                    let _ = writeln!(out, "{role}: {text}");
                }
                ContentBlock::ToolUse { name, input, .. } => {
                    let _ = writeln!(
                        out,
                        "{role} called {name}: {}",
                        shorten(&input.to_string(), SUMMARY_INPUT_CHARS)
                    );
                }
                ContentBlock::ToolResult { content, is_error, .. } => {
                    let text: String = content
                        .iter()
                        .filter_map(|part| match part {
                            ToolResultContent::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect();
                    let label = if *is_error { "Tool error" } else { "Tool result" };
                    let _ = writeln!(out, "{label}: {}", shorten(&text, SUMMARY_RESULT_CHARS));
                }
                ContentBlock::Image { .. } => {
                    let _ = writeln!(out, "{role}: [an image]");
                }
                _ => {}
            }
        }
    }
    out
}

fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_owned(),
    }
}

/// What shrinking a conversation without a model does: how many tool results it cut, and where the dropped part ends.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EmergencyPlan {
    /// The tool results cut short.
    pub(crate) trimmed: usize,
    /// `messages[..cut]` are to be replaced by the marker; `None` when cutting results was enough (or nothing can go).
    pub(crate) cut: Option<usize>,
}

/// Shrinks `messages` toward `target` tokens without asking a model (the summary could not be written): the tool results of
/// all but the last message are cut to a few hundred characters, and if that is not enough the oldest messages are to be
/// dropped, as few as will do, always keeping a few recent ones and every call with its result. `overhead` is what the
/// request holds besides the messages (the system prompt and the tool specs).
pub(crate) fn emergency_plan(
    messages: &mut [Message],
    overhead: u64,
    target: u64,
    keep_recent: usize,
) -> EmergencyPlan {
    let last = messages.len().saturating_sub(1);
    let trimmed = trim_tool_results(messages, last, EMERGENCY_RESULT_CHARS);
    let tokens = |slice: &[Message]| slice.iter().map(estimate_tokens).fold(overhead, u64::saturating_add);
    if tokens(messages) <= target {
        return EmergencyPlan { trimmed, cut: None };
    }
    let marker = chars_to_tokens(EMERGENCY_MARKER.len()) + MESSAGE_TOKENS;
    let mut best = None;
    for keep in (1..=keep_recent.max(1)).rev() {
        let Some(cut) = cut_point(messages, keep) else {
            continue;
        };
        best = Some(cut);
        if tokens(&messages[cut..]).saturating_add(marker) <= target {
            break;
        }
    }
    EmergencyPlan { trimmed, cut: best }
}

/// `text` cut to about `max_tokens` tokens by leaving out its oldest part, with a line that says so. Whole lines only.
pub(crate) fn fit_to_tokens(text: &str, max_tokens: u64) -> String {
    let max_chars = usize::try_from(max_tokens.saturating_mul(4)).unwrap_or(usize::MAX);
    if text.len() <= max_chars {
        return text.to_owned();
    }
    let mut start = text.len() - max_chars;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    // Begin at a line of its own, not in the middle of one.
    let start = text[start..].find('\n').map_or(start, |newline| start + newline + 1);
    format!(
        "[The oldest part of the conversation was left out to fit the summarizer.]\n{}",
        &text[start..]
    )
}

/// The percent of the budget a summary request may use, and the least it is shrunk to.
const SUMMARY_PROMPT_PERCENT: u64 = 60;
const MIN_SUMMARY_PROMPT_TOKENS: u64 = 2_000;

/// Asks `model` for a summary of `messages`; returns its text and the call's usage.
pub(crate) async fn summarize(
    model: &Arc<dyn Model>,
    messages: &[Message],
    policy: &ContextPolicy,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<(String, Usage)> {
    let mut options = ModelOptions::default();
    options.max_tokens = Some(policy.summary_max_tokens);
    // A summary does not need the model to think first: as little reasoning as the provider allows (it also leaves the room to the text).
    options.reasoning = Reasoning::Minimal;
    let text = render(messages);
    // What the summarizer reads must fit its window, which can be smaller than the session's: the request is cut to a share of
    // the budget (oldest part left out), and made smaller again each time the model says it is still too long.
    let base = policy.budget / 100 * SUMMARY_PROMPT_PERCENT;
    let mut last = None;
    for share in SUMMARY_SHRINK_STEPS {
        let prompt = fit_to_tokens(&text, (base / 100 * share).max(MIN_SUMMARY_PROMPT_TOKENS));
        let request = ModelRequest::new(vec![Message::user(prompt)])
            .with_system(SUMMARY_INSTRUCTIONS)
            .with_options(options.clone());
        match complete_with_room(model, request, cancel).await {
            Ok(completion) => {
                let summary = completion.message.text();
                if summary.trim().is_empty() {
                    return Err(Error::new(
                        ErrorKind::Provider,
                        "the summary of the earlier conversation came back empty",
                    ));
                }
                return Ok((summary, completion.usage));
            }
            Err(error) if error.kind() == ErrorKind::ContextTooLong => last = Some(error),
            // The provider did not take the reasoning switch: once more without it, for good.
            Err(error)
                if matches!(error.kind(), ErrorKind::InvalidInput | ErrorKind::Provider)
                    && options.reasoning == Reasoning::Minimal =>
            {
                tracing::warn!(error = %error, "the summary call failed with reasoning minimal; trying again as the provider defaults");
                options.reasoning = Reasoning::Default;
                last = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or_else(|| Error::new(ErrorKind::ContextTooLong, "the summary request never fit the model")))
}

/// The room a summary may take at most when a reasoning model used the first budget thinking.
const SUMMARY_MAX_ROOM: u32 = 16_000;

/// One summary call; when the model reached its output limit with no text (a reasoning model spent the budget thinking), the same
/// call again with four times the room, once.
async fn complete_with_room(
    model: &Arc<dyn Model>,
    request: ModelRequest,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<seshat_model_api::Completion> {
    let first = complete(model.as_ref(), &request, cancel.clone()).await?;
    let spent = first.stop_reason == StopReason::MaxTokens && first.message.text().trim().is_empty();
    let Some(room) = request
        .options
        .max_tokens
        .filter(|&tokens| spent && tokens < SUMMARY_MAX_ROOM)
    else {
        return Ok(first);
    };
    let mut options = request.options.clone();
    options.max_tokens = Some(room.saturating_mul(4).min(SUMMARY_MAX_ROOM));
    let again = complete(model.as_ref(), &request.with_options(options), cancel.clone()).await?;
    // Both calls were paid for, whichever answer is kept.
    Ok(seshat_model_api::Completion {
        usage: first.usage + again.usage,
        ..again
    })
}

/// Whether a message is the summary or the marker a compaction left in the conversation, not something said in it.
pub(crate) fn is_stand_in(message: &Message) -> bool {
    message.role == Role::User && {
        let text = message.text();
        let text = text.trim_start();
        text.starts_with(SUMMARY_HEADER) || text.starts_with(EMERGENCY_MARKER)
    }
}

/// A conversation compacted on demand.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Compaction {
    /// The conversation the model reads from now on: the summary, then the last messages.
    pub messages: Vec<Message>,
    /// The messages the summary replaces, to keep for the person to read.
    pub archived: Vec<Message>,
    /// The estimated tokens of the conversation before.
    pub tokens_before: u64,
    /// And after.
    pub tokens_after: u64,
    /// What the summary call cost.
    pub usage: Usage,
}

/// Compacts `messages` now, instead of waiting for the window to fill: everything but the last `policy.keep_recent`
/// messages is replaced by a summary `model` writes.
///
/// # Errors
///
/// [`ErrorKind::InvalidInput`] when the conversation is too short to compact, or compacting would not make it smaller;
/// the summary call's own error otherwise (a failed summary here is the person's answer, not something to go on past).
pub async fn compact(
    model: &Arc<dyn Model>,
    policy: &ContextPolicy,
    messages: Vec<Message>,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<Compaction> {
    let Some(cut) = cut_point(&messages, policy.keep_recent) else {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "the conversation is too short to compact",
        ));
    };
    let tokens_before: u64 = messages.iter().map(estimate_tokens).sum();
    let (summary, usage) = summarize(model, &messages[..cut], policy, cancel).await?;
    let archived: Vec<Message> = messages[..cut]
        .iter()
        .filter(|message| !is_stand_in(message))
        .cloned()
        .collect();
    let mut kept = vec![summary_message(&summary, pinned_request(&messages[..cut]).as_deref())];
    kept.extend_from_slice(&messages[cut..]);
    let tokens_after: u64 = kept.iter().map(estimate_tokens).sum();
    if tokens_after >= tokens_before {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "compacting would not make the conversation smaller",
        ));
    }
    Ok(Compaction {
        messages: kept,
        archived,
        tokens_before,
        tokens_after,
        usage,
    })
}

/// The person's latest request in `prefix` (the part about to be replaced), to keep word for word: the last user message that
/// holds text (a tool result has none), or, when the only one is the stand-in of an earlier compaction, the request that stand-in
/// already kept.
pub(crate) fn pinned_request(prefix: &[Message]) -> Option<String> {
    for message in prefix.iter().rev().filter(|message| message.role == Role::User) {
        let text = message.text();
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if text.starts_with(SUMMARY_HEADER) || text.starts_with(EMERGENCY_MARKER) {
            return text
                .split_once(REQUEST_HEADER)
                .map(|(_, request)| request.trim().to_owned())
                .filter(|request| !request.is_empty());
        }
        return Some(text.chars().take(PINNED_REQUEST_CHARS).collect());
    }
    None
}

fn with_request(text: String, pinned: Option<&str>) -> String {
    match pinned {
        Some(request) => format!("{text}\n\n{REQUEST_HEADER}\n{request}"),
        None => text,
    }
}

/// The message that replaces the summarized part, with the person's latest request (`pinned`) kept word for word.
pub(crate) fn summary_message(summary: &str, pinned: Option<&str>) -> Message {
    Message::user(with_request(format!("{SUMMARY_HEADER}\n\n{}", summary.trim()), pinned))
}

/// The message that replaces a part dropped without a summary, with the request kept word for word.
pub(crate) fn emergency_message(pinned: Option<&str>) -> Message {
    Message::user(with_request(EMERGENCY_MARKER.to_owned(), pinned))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::{ContentBlock, Message, Role};

    use super::{
        EMERGENCY_MARKER, REQUEST_HEADER, SUMMARY_HEADER, cut_point, emergency_message, emergency_plan, fit_to_tokens,
        pinned_request, render, summary_message, trim_tool_results,
    };

    fn call(id: &str) -> Message {
        Message::new(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: id.into(),
                name: "read".into(),
                input: json!({"path": "a"}),
                provider_data: None,
            }],
        )
    }

    fn result(id: &str, text: &str) -> Message {
        Message::new(Role::User, vec![ContentBlock::tool_result(id, text)])
    }

    #[test]
    fn the_cut_keeps_pairs_together() {
        let messages = vec![
            Message::user("go"),
            call("a"),
            result("a", "1"),
            call("b"),
            result("b", "2"),
            Message::assistant("done"),
        ];
        // Keep the last 2: the cut must fall on an assistant message at or before index 4.
        assert_eq!(cut_point(&messages, 2), Some(3));
        assert_eq!(cut_point(&messages, 1), Some(5));
        assert_eq!(cut_point(&messages, 6), None, "nothing older to summarize");
        assert_eq!(cut_point(&[Message::user("go"), Message::assistant("hi")], 1), Some(1));
    }

    #[test]
    fn old_results_are_trimmed_and_say_so() {
        let mut messages = vec![result("a", &"x".repeat(50)), result("b", &"y".repeat(50))];
        assert_eq!(trim_tool_results(&mut messages, 1, 10), 1);
        let first: Vec<_> = messages[0].tool_results().map(|r| r.content.to_vec()).collect();
        assert_eq!(format!("{first:?}").matches("[... 40 characters trimmed]").count(), 1);
        assert_eq!(messages[1].tool_results().next().unwrap().content.len(), 1);
        assert_eq!(
            trim_tool_results(&mut messages, 2, 10),
            1,
            "the first one is already short"
        );
    }

    #[test]
    fn the_rendering_shortens_tool_payloads() {
        let text = render(&[Message::user("hi"), call("a"), result("a", &"z".repeat(1000))]);
        assert!(text.starts_with("User: hi\nAssistant called read: {\"path\":\"a\"}\nTool result: "));
        assert!(text.trim_end().ends_with("..."));
        assert!(text.len() < 700);
    }

    #[test]
    fn shrinking_without_a_model_cuts_results_first_then_drops_the_oldest_in_whole_pairs() {
        let big = "x".repeat(4_000);
        let mut messages = vec![
            Message::user("go"),
            call("a"),
            result("a", &big),
            call("b"),
            result("b", &big),
            call("c"),
            result("c", "short"),
            Message::assistant("done"),
        ];
        // Room for the results cut short: nothing to drop.
        let plan = emergency_plan(&mut messages, 0, 2_000, 2);
        assert_eq!((plan.trimmed, plan.cut), (2, None));
        // Room for very little: the oldest messages go, at an assistant message so the kept calls keep their results.
        let plan = emergency_plan(&mut messages, 0, 120, 4);
        let cut = plan.cut.unwrap();
        assert_eq!(messages[cut].role, Role::Assistant);
        assert!(cut > 0);
        assert!(EMERGENCY_MARKER.starts_with("[The earlier part"));
        // A conversation that is already small is left alone.
        let mut small = vec![Message::user("hi"), Message::assistant("hello")];
        assert_eq!(emergency_plan(&mut small, 0, 1_000, 2).cut, None);
    }

    #[test]
    fn a_summary_request_is_cut_from_the_oldest_end_at_a_line() {
        let text = "first line
second line
third line
";
        assert_eq!(fit_to_tokens(text, 1_000), text);
        let fitted = fit_to_tokens(text, 5);
        assert!(
            fitted.starts_with("[The oldest part of the conversation was left out"),
            "{fitted}"
        );
        assert!(
            fitted.ends_with(
                "third line
"
            ) && !fitted.contains("first line"),
            "{fitted}"
        );
    }

    #[test]
    fn the_latest_request_is_kept_word_for_word_through_every_compaction() {
        let result = |id: &str| Message::new(Role::User, vec![ContentBlock::tool_result(id, "output")]);
        let history = vec![
            Message::user("first question"),
            Message::assistant("answer"),
            Message::user("  the real task  "),
            call("c1"),
            result("c1"),
        ];
        // The latest user message that holds text; a tool result has none.
        assert_eq!(pinned_request(&history).as_deref(), Some("the real task"));
        assert_eq!(pinned_request(&[Message::assistant("x"), result("c0")]), None);

        // It goes into the summary and into the marker, under its heading.
        let summary = summary_message("did things", Some("the real task")).text();
        assert!(
            summary.starts_with(SUMMARY_HEADER)
                && summary.ends_with(&format!(
                    "{REQUEST_HEADER}
the real task"
                )),
            "{summary}"
        );
        let marker = emergency_message(Some("the real task")).text();
        assert!(marker.starts_with(EMERGENCY_MARKER) && marker.contains("the real task"));
        assert_eq!(
            summary_message("x", None).text(),
            format!(
                "{SUMMARY_HEADER}

x"
            )
        );

        // A second compaction takes it from the stand-in of the first, when no newer request follows it.
        let again = vec![
            summary_message("did things", Some("the real task")),
            call("c2"),
            result("c2"),
        ];
        assert_eq!(pinned_request(&again).as_deref(), Some("the real task"));
        // And a newer request wins.
        let newer = vec![
            summary_message("x", Some("old")),
            Message::assistant("a"),
            Message::user("a newer one"),
        ];
        assert_eq!(pinned_request(&newer).as_deref(), Some("a newer one"));
        // A very long request is kept up to a limit.
        let long = "x".repeat(20_000);
        assert_eq!(pinned_request(&[Message::user(long)]).unwrap().chars().count(), 8_000);
    }
}
