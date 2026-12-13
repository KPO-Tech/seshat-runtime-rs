//! The chat of a local Ollama model as a [`Model`] (13.4): `/api/chat`, streamed, with tool calls and thinking.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use futures_util::stream;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use seshat_core_types::{
    ContentBlock, Error, ErrorKind, Event, ImageSource, Message, Role, StopReason, ToolResultContent, ToolUseId, Usage,
};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest};

use super::OllamaEngine;
use super::ndjson::Lines;

/// Settings of Ollama that no other provider has.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OllamaOptions {
    /// The context window to load the model with (`num_ctx`). Ollama's own default is small (4096 here); a coding
    /// agent wants more. `None` keeps the server's default.
    pub num_ctx: Option<u32>,
    /// How long the model stays in memory after the call. `None` keeps the server's default (5 minutes).
    pub keep_alive: Option<Duration>,
    /// Asks a reasoning model to think (`Some(true)`) or not to (`Some(false)`); `None` leaves it to the model.
    pub think: Option<bool>,
    /// The longest silence, waiting for the answer to start (a model being loaded) or between two chunks.
    pub idle_timeout: Duration,
}

impl Default for OllamaOptions {
    fn default() -> Self {
        Self {
            num_ctx: None,
            keep_alive: None,
            think: None,
            idle_timeout: Duration::from_mins(5),
        }
    }
}

impl OllamaOptions {
    /// Sets the context window.
    #[must_use]
    pub fn with_num_ctx(mut self, num_ctx: u32) -> Self {
        self.num_ctx = Some(num_ctx);
        self
    }

    /// Sets how long the model stays in memory after the call.
    #[must_use]
    pub fn with_keep_alive(mut self, keep_alive: Duration) -> Self {
        self.keep_alive = Some(keep_alive);
        self
    }

    /// Asks a reasoning model to think, or not.
    #[must_use]
    pub fn with_think(mut self, think: bool) -> Self {
        self.think = Some(think);
        self
    }
}

/// A model served by a local Ollama.
#[derive(Clone, Debug)]
pub struct OllamaModel {
    engine: OllamaEngine,
    model: String,
    options: OllamaOptions,
}

impl OllamaModel {
    /// The model `model` (as `OllamaEngine::installed` names it) on `engine`.
    #[must_use]
    pub fn new(engine: OllamaEngine, model: impl Into<String>, options: OllamaOptions) -> Self {
        Self {
            engine,
            model: model.into(),
            options,
        }
    }
}

impl Model for OllamaModel {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        let body = match self.body(request) {
            Ok(body) => body,
            Err(error) => return Box::pin(stream::once(async move { Err(error) })),
        };
        let state = State::Start {
            engine: self.engine.clone(),
            body,
            cancel,
            idle: self.options.idle_timeout,
        };
        Box::pin(stream::unfold(
            Run {
                state,
                queue: VecDeque::new(),
            },
            step,
        ))
    }
}

impl OllamaModel {
    fn body(&self, request: &ModelRequest) -> seshat_core_types::Result<Value> {
        let mut options = Map::new();
        if let Some(num_ctx) = self.options.num_ctx {
            options.insert("num_ctx".into(), json!(num_ctx));
        }
        if let Some(max) = request.options.max_tokens {
            options.insert("num_predict".into(), json!(max));
        }
        if let Some(temperature) = request.options.temperature {
            options.insert("temperature".into(), json!(temperature));
        }
        if !request.options.stop_sequences.is_empty() {
            options.insert("stop".into(), json!(request.options.stop_sequences));
        }
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "messages": messages(request)?,
            "options": options,
        });
        if !request.tools.is_empty() {
            body["tools"] = request
                .tools
                .iter()
                .map(|tool| {
                    json!({"type": "function", "function": {
                        "name": tool.name, "description": tool.description, "parameters": tool.input_schema,
                    }})
                })
                .collect();
        }
        if let Some(think) = self.options.think {
            body["think"] = json!(think);
        }
        if let Some(keep_alive) = self.options.keep_alive {
            body["keep_alive"] = json!(keep_alive.as_secs());
        }
        Ok(body)
    }
}

/// The conversation in Ollama's shape. A tool result is a message of its own, named after the tool that was called.
fn messages(request: &ModelRequest) -> seshat_core_types::Result<Vec<Value>> {
    let mut out = Vec::with_capacity(request.messages.len() + 1);
    if let Some(system) = &request.system {
        out.push(json!({"role": "system", "content": system}));
    }
    let mut tool_names: HashMap<&ToolUseId, &str> = HashMap::new();
    for message in &request.messages {
        match message.role {
            Role::User => push_user(message, &tool_names, &mut out)?,
            Role::Assistant => {
                for call in message.tool_uses() {
                    tool_names.insert(call.id, call.name);
                }
                out.push(assistant(message));
            }
        }
    }
    Ok(out)
}

fn push_user(
    message: &Message,
    tool_names: &HashMap<&ToolUseId, &str>,
    out: &mut Vec<Value>,
) -> seshat_core_types::Result<()> {
    for result in message.tool_results() {
        let text: Vec<String> = result
            .content
            .iter()
            .map(|part| match part {
                ToolResultContent::Text { text } => text.clone(),
                _ => "[image]".to_owned(),
            })
            .collect();
        let mut tool = json!({"role": "tool", "content": text.join("\n")});
        if let Some(name) = tool_names.get(result.tool_use_id) {
            tool["tool_name"] = json!(name);
        }
        out.push(tool);
    }
    let mut text = String::new();
    let mut images = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text: part } => text.push_str(part),
            ContentBlock::Image {
                source: ImageSource::Base64 { data, .. },
            } => images.push(data.clone()),
            ContentBlock::Image { .. } => {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "Ollama takes images as base64 data, not as a URL",
                ));
            }
            _ => {}
        }
    }
    if !text.is_empty() || !images.is_empty() {
        let mut user = json!({"role": "user", "content": text});
        if !images.is_empty() {
            user["images"] = json!(images);
        }
        out.push(user);
    }
    Ok(())
}

fn assistant(message: &Message) -> Value {
    let mut text = String::new();
    let mut thinking = String::new();
    let mut calls = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text: part } => text.push_str(part),
            ContentBlock::Thinking { thinking: part, .. } => thinking.push_str(part),
            ContentBlock::ToolUse { id, name, input, .. } => {
                calls.push(json!({"id": id.as_str(), "function": {"name": name, "arguments": input}}));
            }
            _ => {}
        }
    }
    let mut out = json!({"role": "assistant", "content": text});
    if !thinking.is_empty() {
        out["thinking"] = json!(thinking);
    }
    if !calls.is_empty() {
        out["tool_calls"] = json!(calls);
    }
    out
}

// What comes back.

#[derive(Deserialize)]
struct ChatLine {
    message: Option<Part>,
    #[serde(default)]
    done: bool,
    done_reason: Option<String>,
    prompt_eval_count: Option<u64>,
    eval_count: Option<u64>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Part {
    content: Option<String>,
    thinking: Option<String>,
    #[serde(default)]
    tool_calls: Vec<Call>,
}

#[derive(Deserialize)]
struct Call {
    id: Option<String>,
    function: Function,
}

#[derive(Deserialize)]
struct Function {
    name: String,
    #[serde(default)]
    arguments: Value,
}

/// The message being assembled from the chunks.
#[derive(Default)]
struct Answer {
    text: String,
    thinking: String,
    calls: Vec<(ToolUseId, String, Value)>,
}

impl Answer {
    fn finish(self, line: &ChatLine) -> Event {
        let mut content = Vec::new();
        if !self.thinking.is_empty() {
            content.push(ContentBlock::Thinking {
                thinking: self.thinking,
                provider_data: None,
            });
        }
        if !self.text.is_empty() {
            content.push(ContentBlock::text(self.text));
        }
        let stop_reason = if !self.calls.is_empty() {
            StopReason::ToolUse
        } else if line.done_reason.as_deref() == Some("length") {
            StopReason::MaxTokens
        } else {
            StopReason::EndTurn
        };
        for (id, name, input) in self.calls {
            content.push(ContentBlock::ToolUse {
                id,
                name,
                input,
                provider_data: None,
            });
        }
        Event::MessageFinished {
            message: Message::new(Role::Assistant, content),
            stop_reason,
            usage: Usage {
                input_tokens: line.prompt_eval_count.unwrap_or(0),
                output_tokens: line.eval_count.unwrap_or(0),
                ..Usage::default()
            },
        }
    }
}

enum State {
    Start {
        engine: OllamaEngine,
        body: Value,
        cancel: CancellationToken,
        idle: Duration,
    },
    Reading {
        lines: Lines,
        answer: Answer,
    },
    Done,
}

struct Run {
    state: State,
    queue: VecDeque<Event>,
}

/// The next event of the call. A line may make several events; they wait in the queue.
async fn step(mut run: Run) -> Option<(seshat_core_types::Result<Event>, Run)> {
    loop {
        if let Some(event) = run.queue.pop_front() {
            return Some((Ok(event), run));
        }
        match std::mem::replace(&mut run.state, State::Done) {
            State::Done => return None,
            State::Start {
                engine,
                body,
                cancel,
                idle,
            } => {
                let opened = tokio::select! {
                    () = cancel.cancelled() => Err(Error::cancelled()),
                    response = engine.send("/api/chat", Some(&body), None) => response,
                };
                match opened {
                    Ok(response) => {
                        run.state = State::Reading {
                            lines: Lines::new(response, cancel, Some(idle)),
                            answer: Answer::default(),
                        };
                    }
                    Err(error) => return Some((Err(error), run)),
                }
            }
            State::Reading { mut lines, mut answer } => {
                let line = match lines.next_line().await {
                    Ok(Some(line)) => line,
                    Ok(None) => {
                        let error =
                            Error::new(ErrorKind::Unavailable, "Ollama ended the answer before it was finished");
                        return Some((Err(error), run));
                    }
                    Err(error) => return Some((Err(error), run)),
                };
                let parsed: ChatLine = match serde_json::from_slice(&line) {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        let error = Error::new(ErrorKind::Provider, "Ollama's chat sent something unexpected")
                            .with_source(error);
                        return Some((Err(error), run));
                    }
                };
                if let Some(message) = parsed.error {
                    return Some((Err(Error::new(ErrorKind::Provider, format!("Ollama: {message}"))), run));
                }
                if let Some(part) = &parsed.message {
                    absorb(part, &mut answer, &mut run.queue);
                }
                if parsed.done {
                    run.queue.push_back(answer.finish(&parsed));
                } else {
                    run.state = State::Reading { lines, answer };
                }
            }
        }
    }
}

fn absorb(part: &Part, answer: &mut Answer, queue: &mut VecDeque<Event>) {
    if let Some(thinking) = part.thinking.as_deref().filter(|text| !text.is_empty()) {
        answer.thinking.push_str(thinking);
        queue.push_back(Event::ThinkingDelta {
            thinking: thinking.to_owned(),
        });
    }
    if let Some(text) = part.content.as_deref().filter(|text| !text.is_empty()) {
        answer.text.push_str(text);
        queue.push_back(Event::TextDelta { text: text.to_owned() });
    }
    for call in &part.tool_calls {
        let id = ToolUseId::new(
            call.id
                .clone()
                .unwrap_or_else(|| format!("ollama_{}", answer.calls.len())),
        );
        let name = call.function.name.clone();
        // A model that sends no arguments calls the tool with none.
        let input = if call.function.arguments.is_null() {
            json!({})
        } else {
            call.function.arguments.clone()
        };
        queue.push_back(Event::ToolCallStarted {
            id: id.clone(),
            name: name.clone(),
        });
        queue.push_back(Event::ToolCallReady {
            id: id.clone(),
            name: name.clone(),
            input: input.clone(),
        });
        answer.calls.push((id, name, input));
    }
}
