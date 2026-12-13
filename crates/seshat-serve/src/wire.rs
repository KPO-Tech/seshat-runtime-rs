//! The events of a turn as the `SeshatOS` frontend reads them.
//!
//! [`Mapper`] turns the host's [`TurnEvent`]s into frames: unnamed `data:` lines for the message stream, `runtime`
//! events for everything around it, `session_titled`, then `done` or `error`. It is a pure function of the events it is
//! given, so what the frontend will see is tested with no network. The shapes are the frontend's own types
//! (`api/types.ts`, `components/chat/streaming/runtimeTypes.ts`).

use std::collections::HashMap;

use serde_json::{Map, Value, json};
use seshat_agent_loop::Stop;
use seshat_core_human::Authorization;
use seshat_core_types::Usage;
use seshat_host::{CallChanges, TurnEvent};

use crate::messages::say_changes;

/// One frame of the stream.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Frame {
    /// A message stream event, sent with no event name.
    Chunk(Value),
    /// `event: runtime`.
    Runtime(Value),
    /// `event: session_titled`.
    Titled(Value),
    /// `event: done`: the last frame of a turn that ended.
    Done(Value),
    /// `event: error`: the last frame of a turn that could not go on.
    Error(Value),
}

impl Frame {
    /// The SSE event name, if the frame has one.
    #[must_use]
    pub fn event(&self) -> Option<&'static str> {
        match self {
            Self::Chunk(_) => None,
            Self::Runtime(_) => Some("runtime"),
            Self::Titled(_) => Some("session_titled"),
            Self::Done(_) => Some("done"),
            Self::Error(_) => Some("error"),
        }
    }

    /// The JSON the frame carries.
    #[must_use]
    pub fn data(&self) -> &Value {
        match self {
            Self::Chunk(v) | Self::Runtime(v) | Self::Titled(v) | Self::Done(v) | Self::Error(v) => v,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Text,
    Thinking,
}

/// How a turn ended, kept for the `done` frame.
#[derive(Clone, Debug)]
struct Ended {
    stop_reason: &'static str,
    turns: u32,
    usage: Usage,
}

/// Turns the events of one turn into frames.
#[derive(Debug)]
pub struct Mapper {
    session: String,
    open: Option<Open>,
    /// The tool calls in flight: id to name and input, so a result can say what it is the result of.
    tools: HashMap<String, (String, Value)>,
    planning: bool,
    ended: Option<Ended>,
    /// The children of `agent` calls running, by the parent's call id.
    children: HashMap<String, Child>,
    /// The calls that start a child in the background, until that child ends: call id to tool name. Their answer
    /// comes at once and is not the child's end (see [`starts_in_background`]).
    background: HashMap<String, String>,
    /// A retry was announced and nothing came after it yet: the page shows a waiting line until something does.
    retrying: bool,
    /// The files changed by the call whose result is the next event (25.4).
    changed: Option<CallChanges>,
}

/// Whether a call starts a child that goes on after the call answers: `spawn_agent`, or `agent` with
/// `run_in_background`. The page tells such an answer from the child's end by `metadata.background`, and learns the
/// end from a second `tool.progress` with `metadata.subagent_finished` (the Go backend's protocol).
fn starts_in_background(name: &str, input: &Value) -> bool {
    name == "spawn_agent" || (name == "agent" && input.get("run_in_background").and_then(Value::as_bool) == Some(true))
}

/// What the frames of one child need to remember: its open block and its tool calls in flight.
#[derive(Debug, Default)]
struct Child {
    open: Option<Open>,
    tools: HashMap<String, (String, Value)>,
}

/// The kind of a provider's failure, from its message, in the frontend's names (`streamErrors.ts`): what to tell the
/// person to do differs (sign in again, another model, wait, check the network).
#[must_use]
pub fn error_kind_of(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&["http 401", "unauthorized", "invalid api key", "refused the key"]) {
        "auth"
    } else if has(&[
        "http 403",
        "forbidden",
        "subscription tier",
        "not available in your",
        "not allowed",
    ]) {
        "access"
    } else if has(&["http 429", "rate limit", "rate_limit", "too many requests"]) {
        "rate_limit"
    } else if has(&["context length", "context_length", "too long", "maximum context"]) {
        "context_length"
    } else if has(&["timed out", "timeout", "could not be reached", "connection", "dns"]) {
        "network"
    } else {
        "provider"
    }
}

/// The stop reason words the frontend knows (Anthropic's where there is one).
#[must_use]
pub fn stop_reason(stop: Stop) -> &'static str {
    seshat_host::stop_word(stop)
}

fn usage_json(usage: &Usage) -> Value {
    let mut map = Map::new();
    map.insert("input_tokens".into(), usage.input_tokens.into());
    map.insert("output_tokens".into(), usage.output_tokens.into());
    if usage.cache_read_tokens > 0 {
        map.insert("cache_read_input_tokens".into(), usage.cache_read_tokens.into());
    }
    if usage.cache_write_tokens > 0 {
        map.insert("cache_creation_input_tokens".into(), usage.cache_write_tokens.into());
    }
    Value::Object(map)
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() <= max {
        line.to_owned()
    } else {
        let cut: String = line.chars().take(max).collect();
        format!("{cut}…")
    }
}

impl Mapper {
    /// A mapper for a turn in `session`.
    #[must_use]
    pub fn new(session: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            open: None,
            tools: HashMap::new(),
            planning: false,
            ended: None,
            children: HashMap::new(),
            background: HashMap::new(),
            retrying: false,
            changed: None,
        }
    }

    /// Says what the call whose result is mapped next changed in the folder.
    pub fn changed(&mut self, changes: CallChanges) {
        self.changed = Some(changes);
    }

    /// The session the frames are about.
    #[must_use]
    pub fn session(&self) -> &str {
        &self.session
    }

    fn runtime(kind: &str, fields: Value) -> Frame {
        let mut object = match fields {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        object.insert("type".into(), kind.into());
        Frame::Runtime(Value::Object(object))
    }

    /// A runtime frame about the child of the parent's call `call`: the page draws it inside that call.
    fn child_runtime(call: &str, kind: &str, fields: Value) -> Frame {
        let mut object = match fields {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        object.insert("type".into(), kind.into());
        object.insert("agent_tool_use_id".into(), call.into());
        Frame::Runtime(Value::Object(object))
    }

    /// A chunk of a child's text, wrapped as the page reads a child's stream (`response.chunk`).
    fn child_chunk(call: &str, chunk: Value) -> Frame {
        let mut fields = Map::new();
        fields.insert("chunk".into(), chunk);
        Self::child_runtime(call, "response.chunk", Value::Object(fields))
    }

    /// The frames of one step of a child: the same shapes as the parent's own, tagged with the parent's call.
    fn child(&mut self, call: &str, event: &seshat_host::ChildEvent, frames: &mut Vec<Frame>) {
        use seshat_host::ChildEvent;
        let child = self.children.entry(call.to_owned()).or_default();
        let close = |child: &mut Child, frames: &mut Vec<Frame>| {
            if child.open.take().is_some() {
                frames.push(Self::child_chunk(call, json!({"type": "content_block_stop"})));
            }
        };
        match event {
            ChildEvent::Started {
                agent_type,
                task,
                agent_id,
                resumed,
            } => self.child_started(call, agent_type, task, agent_id.as_deref(), *resumed, frames),
            ChildEvent::Text(text) | ChildEvent::Thinking(text) => {
                let kind = if matches!(event, ChildEvent::Text(_)) {
                    Open::Text
                } else {
                    Open::Thinking
                };
                if child.open != Some(kind) {
                    close(child, frames);
                    let block = match kind {
                        Open::Text => json!({"type": "text", "text": ""}),
                        Open::Thinking => json!({"type": "thinking", "thinking": ""}),
                    };
                    frames.push(Self::child_chunk(
                        call,
                        json!({"type": "content_block_start", "content_block": block}),
                    ));
                    child.open = Some(kind);
                }
                let delta_type = if kind == Open::Text {
                    "text_delta"
                } else {
                    "thinking_delta"
                };
                frames.push(Self::child_chunk(
                    call,
                    json!({"type": "content_block_delta", "delta": text, "delta_type": delta_type}),
                ));
            }
            ChildEvent::ToolCall { id, name, input } => {
                close(child, frames);
                child
                    .tools
                    .insert(id.as_str().to_owned(), (name.clone(), input.clone()));
                frames.push(Self::child_runtime(
                    call,
                    "tool.progress",
                    json!({"tool_progress": {
                        "tool_name": name,
                        "tool_use_id": id.as_str(),
                        "stage": "running",
                        "metadata": {"tool_input": input},
                    }}),
                ));
            }
            ChildEvent::ToolResult { id, text, is_error } => {
                let (name, input) = child
                    .tools
                    .remove(id.as_str())
                    .unwrap_or_else(|| (String::new(), Value::Null));
                frames.push(Self::child_runtime(
                    call,
                    "tool.progress",
                    json!({"tool_progress": {
                        "tool_name": name,
                        "tool_use_id": id.as_str(),
                        "stage": if *is_error { "failed" } else { "completed" },
                        "message": first_line(text, 200),
                        "metadata": {"content": text, "tool_input": input},
                    }}),
                ));
            }
            ChildEvent::Ended { turns, usage, error } => {
                close(child, frames);
                self.children.remove(call);
                frames.push(match error {
                    Some(error) => Self::child_runtime(call, "turn.failed", json!({ "error": error })),
                    None => Self::child_runtime(
                        call,
                        "turn.completed",
                        json!({"turn_number": turns, "usage": usage_json(usage)}),
                    ),
                });
                self.background_end(call, *turns, error.as_deref(), frames);
            }
            _ => {}
        }
    }

    /// The start of a child, or its resumption after a message: the child's `turn.started` and the id the panel knows
    /// it by.
    fn child_started(
        &mut self,
        call: &str,
        agent_type: &str,
        task: &str,
        agent_id: Option<&str>,
        resumed: bool,
        frames: &mut Vec<Frame>,
    ) {
        // A child carrying on after a message runs in the background: its end is told to this call.
        if resumed {
            self.background.insert(call.to_owned(), "spawn_agent".to_owned());
        }
        frames.push(Self::child_runtime(
            call,
            "turn.started",
            json!({
                "turn_number": 1,
                "agent_event": {"agent_role": agent_type, "status": "running", "resumed": resumed},
                "description": task,
            }),
        ));
        // The id the panel shows and stops it by (`/subagents/{id}/cancel`, which knows both): its agent id
        // when it has one (the id `send_agent_message` names), else the call that started it.
        let id = agent_id.unwrap_or(call);
        frames.push(Self::child_runtime(
            call,
            "agent.spawn.end",
            json!({"agent_event": {"call_id": call, "agent_id": id, "agent_role": agent_type, "status": "running"}}),
        ));
    }

    /// The end of a child started in the background, told to its call (the call itself answered long ago): the second
    /// `tool.progress` the page waits for, marked `subagent_finished`. Nothing for a child in the foreground.
    fn background_end(&mut self, call: &str, turns: u32, error: Option<&str>, frames: &mut Vec<Frame>) {
        let Some(name) = self.background.remove(call) else {
            return;
        };
        let mut progress = json!({
            "tool_name": name,
            "tool_use_id": call,
            "stage": if error.is_some() { "failed" } else { "completed" },
            "metadata": {"subagent_finished": true, "background": true, "turns": turns},
        });
        if let Some(error) = error {
            progress["message"] = first_line(error, 200).into();
        }
        frames.push(Self::runtime("tool.progress", json!({ "tool_progress": progress })));
    }

    /// Closes the open block, if there is one.
    fn close(&mut self, frames: &mut Vec<Frame>) {
        if self.open.take().is_some() {
            frames.push(Frame::Chunk(json!({"type": "content_block_stop"})));
        }
    }

    /// Opens a block of `kind` (closing a different one first) and gives a piece to it.
    fn piece(&mut self, kind: Open, text: &str, frames: &mut Vec<Frame>) {
        if self.open != Some(kind) {
            self.close(frames);
            let block = match kind {
                Open::Text => json!({"type": "text", "text": ""}),
                Open::Thinking => json!({"type": "thinking", "thinking": ""}),
            };
            frames.push(Frame::Chunk(
                json!({"type": "content_block_start", "content_block": block}),
            ));
            self.open = Some(kind);
        }
        let delta_type = if kind == Open::Text {
            "text_delta"
        } else {
            "thinking_delta"
        };
        frames.push(Frame::Chunk(
            json!({"type": "content_block_delta", "delta": text, "delta_type": delta_type}),
        ));
    }

    fn mode(&self) -> &'static str {
        if self.planning { "plan" } else { "execute" }
    }

    /// The frames of one event. A `Finished` event gives the end of the message and `turn.completed`; the `done` frame
    /// needs the session's messages and comes from [`Mapper::done`].
    #[allow(clippy::too_many_lines)] // One arm for each kind of event: a table.
    pub fn map(&mut self, event: &TurnEvent) -> Vec<Frame> {
        let mut frames = Vec::new();
        if self.retrying && !matches!(event, TurnEvent::Retrying { .. }) {
            self.retrying = false;
            frames.push(Self::runtime(
                "model.retrying",
                json!({"session_id": self.session, "resumed": true}),
            ));
        }
        match event {
            TurnEvent::Retrying {
                attempt,
                wait_secs,
                reason,
            } => {
                // What was streamed of the failed call is void: its block ends, and the page drops it.
                self.close(&mut frames);
                self.retrying = true;
                frames.push(Self::runtime(
                    "model.retrying",
                    json!({"session_id": self.session, "attempt": attempt, "wait_secs": wait_secs, "reason": reason, "resumed": false}),
                ));
            }
            TurnEvent::FellBack { model, reason } => {
                // What was streamed of the failed call is void, as for a retry.
                self.close(&mut frames);
                frames.push(Self::runtime(
                    "model.fallback",
                    json!({"session_id": self.session, "model": model, "reason": reason}),
                ));
            }
            TurnEvent::Started { session, .. } => {
                session.as_str().clone_into(&mut self.session);
                frames.push(Self::runtime(
                    "turn.started",
                    json!({"session_id": self.session, "turn_number": 1, "execution_mode": self.mode()}),
                ));
            }
            TurnEvent::Titled { title } => {
                frames.push(Frame::Titled(
                    json!({"session_id": self.session, "title": title, "provisional": true}),
                ));
            }
            TurnEvent::Text { text } => self.piece(Open::Text, text, &mut frames),
            TurnEvent::Thinking { text } => self.piece(Open::Thinking, text, &mut frames),
            TurnEvent::ToolCall { id, name, input } => {
                self.close(&mut frames);
                self.tools.insert(id.as_str().to_owned(), (name.clone(), input.clone()));
                if starts_in_background(name, input) {
                    self.background.insert(id.as_str().to_owned(), name.clone());
                }
                frames.push(Self::runtime(
                    "tool.progress",
                    json!({"tool_progress": {
                        "tool_name": name,
                        "tool_use_id": id.as_str(),
                        "stage": "running",
                        "metadata": {"tool_input": input},
                    }}),
                ));
            }
            TurnEvent::ToolResult { id, text, is_error } => {
                let changed = self.changed.take();
                let (name, input) = self
                    .tools
                    .remove(id.as_str())
                    .unwrap_or_else(|| (String::new(), Value::Null));
                let mut metadata = json!({"content": text, "tool_input": input});
                if *is_error {
                    // A call that failed started nothing: no end to wait for.
                    self.background.remove(id.as_str());
                } else if self.background.contains_key(id.as_str()) {
                    // The child goes on: this answer is not its end.
                    metadata["background"] = true.into();
                }
                if let Some(changed) = changed {
                    say_changes(&mut metadata, &changed);
                }
                frames.push(Self::runtime(
                    "tool.progress",
                    json!({"tool_progress": {
                        "tool_name": name,
                        "tool_use_id": id.as_str(),
                        "stage": if *is_error { "failed" } else { "completed" },
                        "message": first_line(text, 200),
                        "metadata": metadata,
                    }}),
                ));
            }
            TurnEvent::Denied { id, name, reason } => {
                let input = self.tools.remove(id.as_str()).map_or(Value::Null, |(_, input)| input);
                frames.push(Self::runtime(
                    "tool.progress",
                    json!({"tool_progress": {
                        "tool_name": name,
                        "tool_use_id": id.as_str(),
                        "stage": "failed",
                        "message": first_line(reason, 200),
                        "metadata": {"content": reason, "tool_input": input},
                    }}),
                ));
            }
            TurnEvent::ApprovalRequested {
                tool_use_id,
                tool,
                input,
                reason,
                each,
                ..
            } => {
                self.close(&mut frames);
                let description = if reason.trim().is_empty() {
                    format!("{tool} {}", first_line(&input.to_string(), 160))
                } else {
                    reason.clone()
                };
                frames.push(Self::runtime(
                    "tool.permission_required",
                    json!({"permission_request": {
                        "tool_use_id": tool_use_id.as_str(),
                        "tool_name": tool,
                        "tool_input": input,
                        "description": description,
                        "each_time": each,
                    }}),
                ));
            }
            TurnEvent::QuestionAsked { request_id, questions } => {
                self.close(&mut frames);
                for (n, question) in questions.iter().enumerate() {
                    let options: Vec<Value> = question
                        .options
                        .iter()
                        .map(|o| json!({"label": o.label, "value": o.label, "description": o.description}))
                        .collect();
                    let mut metadata = json!({
                        "prompt_id": prompt_id(request_id, n),
                        "tool_name": "ask_user_question",
                        "header": question.header,
                        "multi_select": question.multi_select,
                        "question_index": n,
                        "question_count": questions.len(),
                    });
                    // A permission the host asks for itself is named apart, with what it is about.
                    if let Some(asked) = question.authorization.as_ref().and_then(authorization) {
                        metadata["tool_name"] = json!("authorization");
                        metadata["authorization"] = asked;
                    }
                    frames.push(Self::runtime(
                        "prompt.request",
                        json!({"prompt_request": {
                            "type": "choice",
                            "message": question.question,
                            "options": options,
                            "metadata": metadata,
                        }}),
                    ));
                }
            }
            TurnEvent::Compacted {
                tokens_before,
                tokens_after,
                ..
            } => frames.push(Self::runtime(
                "context.compacted",
                json!({"compaction_event": {"pre_compact_tokens": tokens_before, "post_compact_tokens": tokens_after}}),
            )),
            // How full the context is while the turn runs: the composer's gauge and the Context card move with it.
            TurnEvent::ContextUsed {
                used,
                estimated,
                window,
                compact_at,
            } => frames.push(Self::runtime(
                "context.usage",
                json!({"context_usage_event": {
                    "used_tokens": used,
                    "window_tokens": window,
                    "auto_compact_at_tokens": compact_at,
                    // Go's words: an estimate before a call, the provider's figure after it.
                    "source": if *estimated { "estimate" } else { "reported" },
                }}),
            )),
            TurnEvent::PlanMode { planning } => {
                self.planning = *planning;
                frames.push(Self::runtime(
                    "execution_mode.changed",
                    json!({"execution_mode": self.mode()}),
                ));
            }
            TurnEvent::PlanSubmitted { plan } | TurnEvent::PlanDecided { plan } => frames.push(Self::runtime(
                "plan.submitted",
                json!({"plan_event": {
                    "plan_id": plan.id,
                    "slug": plan.slug,
                    "filename": plan.filename,
                    "status": plan.status.word(),
                    "version": plan.version,
                }}),
            )),
            TurnEvent::Finished {
                stop,
                error: Some(message),
                ..
            } if stop_reason(*stop) == "error" => {
                // A turn that stopped on an error says why, as a failed one does: the page shows the provider's own words
                // under a title for their kind (it had only an empty answer to show).
                self.close(&mut frames);
                frames.push(Self::runtime(
                    "turn.failed",
                    json!({"session_id": self.session, "error": message}),
                ));
                let kind = error_kind_of(message);
                frames.push(Frame::Error(json!({
                    "error": message,
                    "error_kind": kind,
                    "retryable": matches!(kind, "rate_limit" | "network" | "provider"),
                })));
            }
            TurnEvent::Finished { stop, turns, usage, .. } => {
                self.close(&mut frames);
                let reason = stop_reason(*stop);
                self.ended = Some(Ended {
                    stop_reason: reason,
                    turns: *turns,
                    usage: *usage,
                });
                frames.push(Frame::Chunk(json!({"type": "message_stop", "stop_reason": reason})));
                frames.push(Self::runtime(
                    "turn.completed",
                    json!({
                        "session_id": self.session,
                        "turn_number": turns,
                        "execution_mode": self.mode(),
                        "stop_reason": reason,
                        "usage": usage_json(usage),
                    }),
                ));
            }
            TurnEvent::Failed { message } => {
                self.close(&mut frames);
                frames.push(Self::runtime(
                    "turn.failed",
                    json!({"session_id": self.session, "error": message}),
                ));
                frames.push(Frame::Error(
                    json!({"error": message, "error_kind": "internal", "retryable": false}),
                ));
            }
            TurnEvent::SubAgent { call, event } => self.child(call.as_str(), event, &mut frames),
            // Tasks are read from `/tasks`; what memory kept is not drawn.
            _ => {}
        }
        frames
    }

    /// The frames of a workflow step's turn that runs in a session of its own (14.20e1): shown as a child's, under
    /// the step's key, as a sub-agent is under its call. A request to the person (an approval, a question) comes as the
    /// chat's own, so it is answered where they look.
    pub fn step(&mut self, call: &str, event: &TurnEvent) -> Vec<Frame> {
        use seshat_host::ChildEvent;
        let child = match event {
            TurnEvent::Text { text } => ChildEvent::Text(text.clone()),
            TurnEvent::Thinking { text } => ChildEvent::Thinking(text.clone()),
            TurnEvent::ToolCall { id, name, input } => ChildEvent::ToolCall {
                id: id.clone(),
                name: name.clone(),
                input: input.clone(),
            },
            TurnEvent::ToolResult { id, text, is_error } => ChildEvent::ToolResult {
                id: id.clone(),
                text: text.clone(),
                is_error: *is_error,
            },
            TurnEvent::Finished {
                turns, usage, error, ..
            } => ChildEvent::Ended {
                turns: *turns,
                usage: *usage,
                error: error.clone(),
            },
            TurnEvent::Failed { message } => ChildEvent::Ended {
                turns: 0,
                usage: seshat_core_types::Usage::default(),
                error: Some(message.clone()),
            },
            TurnEvent::ApprovalRequested { .. } | TurnEvent::QuestionAsked { .. } => return self.map(event),
            _ => return Vec::new(),
        };
        let mut frames = Vec::new();
        self.child(call, &child, &mut frames);
        frames
    }

    /// The start of a workflow step in a session of its own: a child's start, its type the step's preset.
    pub fn step_started(&mut self, call: &str, agent_type: &str, task: &str) -> Vec<Frame> {
        let mut frames = Vec::new();
        self.child_started(call, agent_type, task, None, false, &mut frames);
        frames
    }

    /// The `done` frame, once the turn has finished: the session's messages, as the frontend replaces its own with.
    /// `None` when the turn has not finished (it failed, or is still running).
    #[must_use]
    pub fn done(&self, messages: &[Value]) -> Option<Frame> {
        let ended = self.ended.as_ref()?;
        Some(Frame::Done(json!({
            "session_id": self.session,
            "messages": messages,
            "stop_reason": ended.stop_reason,
            "turn_number": ended.turns,
            "usage": usage_json(&ended.usage),
        })))
    }
}

/// The id a question of a request is answered under: `<request>.<n>`. The page puts it in an address as it is
/// (`/prompts/{id}`), so it holds nothing an address reads otherwise (it was `#`, which made the rest a fragment: no
/// answer ever reached the host).
#[must_use]
pub fn prompt_id(request_id: &str, index: usize) -> String {
    format!("{request_id}.{index}")
}

/// What a permission is about, as the page reads it; `None` for a kind this server does not know, which is then shown
/// as the question it also is.
fn authorization(asked: &Authorization) -> Option<Value> {
    Some(match asked {
        Authorization::Places {
            places,
            reason,
            runs_later,
            shared,
        } => {
            let places: Vec<Value> = places
                .iter()
                .map(|place| json!({"path": place.path, "write": place.write}))
                .collect();
            json!({
                "kind": "places",
                "places": places,
                "reason": reason,
                "runs_later": runs_later,
                "shared": shared,
            })
        }
        Authorization::OutsideSandbox { script, shell, reason } => {
            json!({"kind": "outside_sandbox", "code": script, "language": shell, "reason": reason})
        }
        Authorization::BrowserCode { code, reason } => {
            json!({"kind": "browser_code", "code": code, "language": "javascript", "reason": reason})
        }
        Authorization::CardDone { title, reason } => {
            json!({"kind": "card_done", "title": title, "reason": reason})
        }
        Authorization::MilestoneReached { title, reason } => {
            json!({"kind": "milestone_reached", "title": title, "reason": reason})
        }
        _ => return None,
    })
}
