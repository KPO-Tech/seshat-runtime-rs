## Phase 1 — Core types (`seshat-core`)

### [x] 1.1 Messages and content (2026-11-12)
`Role`, `Message`, `ContentBlock` (text, image, tool use, tool result, thinking), `ToolUseId`. Serde with a stable,
documented JSON shape. Helpers to build and read messages.
- **Look:** Go `internal/types`; Wayland `crates/wcore-types/src`.
- **Exit:** unit tests and JSON round-trip tests for every variant; doc examples compile.
- **Design:**
  - `Role` is `User` or `Assistant`. System instructions are not a message: they are a field of the model request
    (step 2.1). Tool results travel in a `User` message, as content blocks; each provider maps that to its own wire
    format (an OpenAI `tool` message, an Anthropic `tool_result` block).
  - `Message { role, content: Vec<ContentBlock> }`, with `Message::user(text)`, `Message::assistant(text)`,
    `Message::new(role, blocks)`, and readers: `text()` (all text blocks joined), `tool_uses()`, `tool_results()`.
  - `ContentBlock` (`#[non_exhaustive]`, JSON tagged by `"type"` in snake case):
    `Text { text }`, `Image { source }`, `ToolUse { id, name, input, provider_data }`,
    `ToolResult { tool_use_id, content, is_error }`, `Thinking { thinking, provider_data }`.
  - `provider_data: Option<serde_json::Value>` keeps, untouched, what a provider requires back on the next turn
    (Anthropic's thinking signature, Gemini's thought signature). Omitted from JSON when absent. The idea comes from
    Wayland's `extra` field.
  - `ToolResult.content` is a list of `ToolResultContent` (`Text` or `Image`), so a tool can return a screenshot;
    `ContentBlock::tool_result(id, text)` and `ContentBlock::tool_error(id, text)` cover the common case, and
    `ContentBlock::text(text)` builds a text block. `is_error` is omitted from JSON when false.
  - `ImageSource` is `Base64 { media_type, data }` or `Url { url }`.
  - `ToolUseId` is a transparent newtype over `String` (serialized as a plain string).
  - New dependencies: `serde` (derive) for the JSON shape, `serde_json` for `Value` (tool input, provider data).

### [x] 1.2 Tool specs, usage and stop reasons (2026-11-12)
`ToolSpec` (name, description, JSON schema), `Usage` (input, output, cache tokens), `StopReason`.
- **Exit:** tests; a schema written by hand and one generated (step 3.1) produce the same `ToolSpec`.
- **Design:**
  - `ToolSpec { name, description, input_schema: serde_json::Value }`, built with `ToolSpec::new`. It is what the
    model sees, nothing else: no category, no metadata, no handler (the handler is the `Tool` trait of step 3.1).
    Name rules (providers accept `^[a-zA-Z0-9_-]{1,64}$`) are checked by the registry in 3.1, not here, so the type
    stays plain data. The hand-written vs generated comparison of the exit runs in 3.1, where generation exists; this
    step tests the hand-written side and the JSON shape.
  - `Usage { input_tokens, output_tokens, cache_read_tokens, cache_write_tokens }`, all `u64`. The input classes are
    disjoint (`input_tokens` is uncached input only), as in Wayland's `TokenUsage`; `total_input_tokens()` and
    `total_tokens()` add them. `Usage` implements `Add` and `AddAssign` so a turn, an agent run and a team can sum
    their calls; every sum saturates instead of overflowing. The cache fields are omitted from JSON when zero and
    default to zero when absent. Cost is not here: it is priced from a catalog in step 9.5.
  - `StopReason` (`#[non_exhaustive]`, snake case): `EndTurn`, `ToolUse`, `MaxTokens`, `StopSequence`, `Refusal`. It
    says why the provider stopped one call. Limits the agent imposes (max turns, budget) are not stop reasons: they
    belong to the agent's outcome in phase 4. Each provider maps its own values in 2.2 / 2.3.

### [x] 1.3 Stream events and errors (2026-11-12)
The event enum every level streams: text delta, thinking delta, tool call started / input delta / ready, tool result,
usage, turn finished, error. A shared `Error` type with kinds (provider, tool, cancelled, limit, invalid input).
- **Look:** Go `internal/engine/streaming_tools.go`; Wayland `crates/wcore-protocol/src`.
- **Exit:** tests; the enum is `#[non_exhaustive]` and documented.
- **Design:**
  - `Event` (`#[non_exhaustive]`, JSON tagged by `"type"` in snake case, so a host can read it as JSON lines):
    `TextDelta { text }`, `ThinkingDelta { thinking }`, `ToolCallStarted { id, name }`,
    `ToolCallInputDelta { id, json }` (a fragment of the argument JSON, as streamed), `ToolCallReady { id, name, input }`
    (arguments complete and parsed), `ToolResult { tool_use_id, content, is_error }`, and
    `MessageFinished { message, stop_reason, usage }`.
  - `MessageFinished` carries the assembled assistant `Message`, so what the deltas only hint at (thinking signatures,
    `provider_data` of tool calls) arrives whole. It replaces the separate "usage" and "turn finished" events of the
    first draft: usage is known when a message ends, and the end of a whole agent run is the agent's outcome
    (phase 4), not an event of this crate.
  - There is no error variant. A stream yields `Result<Event, Error>` and ends after an error: that is the Rust
    convention, it keeps `Error` free to hold its source (which is neither `Clone` nor serializable), and a failed tool
    is not an error of the stream but a `ToolResult` with `is_error`.
  - `Error` is a struct: `kind()`, a message, and an optional source (`Box<dyn std::error::Error + Send + Sync>`),
    built with `Error::new(kind, message)` and `.with_source(err)`, with `Error::cancelled()` for the common case.
    `ErrorKind` (`#[non_exhaustive]`): `Provider`, `Tool`, `Cancelled`, `Limit`, `InvalidInput`. A kind enum rather
    than one variant per failure keeps the type stable while crates add failures; provider detail that drives retries
    (rate limits, retry delay) is added in 2.2 when a real provider needs it. `seshat_core::Result<T>` is the alias.
  - New dependency: `thiserror` 2, the error rule of `AGENTS.md`.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 1.3 | `seshat_core::{event, error}`: `Event` (text and thinking deltas, tool call started / input delta / ready, tool result, message finished with the assembled message, stop reason and usage), `Error` (kind, message, optional source) with `ErrorKind` (provider, tool, cancelled, limit, invalid input) and the `Result` alias. Changes from the first draft, recorded in the design: no error variant (streams yield `Result<Event, Error>`), no separate usage or turn-finished event. New dependency: `thiserror` 2. Eight tests and one doc example. Phase 1 complete. |
| 2026-11-12 | 1.2 | `seshat_core::{tool, usage}`: `ToolSpec` (name, description, input schema), `Usage` (disjoint input classes, saturating `Add`/`AddAssign` and totals, zero cache fields omitted), `StopReason` (end turn, tool use, max tokens, stop sequence, refusal; agent limits excluded). No new dependency. Six tests and two doc examples; the generated-schema half of the exit moves to 3.1, where generation exists. |
| 2026-11-12 | 1.1 | `seshat_core::{content, message}`: `Role`, `Message`, `ContentBlock` (text, image, tool use, tool result, thinking), `ToolResultContent`, `ImageSource`, `ToolUseId`. First dependencies: `serde` (derive) and `serde_json`. Eight tests pin the exact JSON of every variant, the omitted optional fields, the rejection of an unknown block type and the readers; one doc example. Clippy's test exemption covers `#[test]` functions only, so the shared test helper carries its own `allow`. |
