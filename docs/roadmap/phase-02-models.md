## Phase 2 — Models (`seshat-model`)

### [x] 2.1 Model trait and scripted model (2026-11-12)
`trait Model { fn stream(&self, request, cancel) -> Stream<ModelEvent> }`, the request type (system, messages, tools,
options), and `ScriptedModel` that replays a script of turns (text, tool calls, errors, delays). Every later test uses it.
- **Exit:** scripted model tests, including cancellation mid-stream and an error mid-stream.
- **Design:**
  - New crate `seshat-model`, depending on `seshat-core`.
  - `trait Model: Send + Sync { fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream; }`
    with `EventStream = Pin<Box<dyn Stream<Item = seshat_core::Result<Event>> + Send + 'static>>`. A plain method
    returning a boxed stream keeps the trait object-safe (agents hold an `Arc<dyn Model>`) without `async-trait`.
  - The request is borrowed and the stream owns nothing of it: a provider turns the request into its wire body when
    `stream` is called, so a call never clones the conversation history.
  - The stream yields the model-level events of `seshat_core::Event` (text and thinking deltas, tool call started /
    input delta / ready) and ends with one `MessageFinished`, or with an error. Cancelling the token makes it yield
    `Error::cancelled()` and end.
  - `ModelRequest` (`#[non_exhaustive]`): `system: Option<String>`, `messages`, `tools: Vec<ToolSpec>`,
    `options: ModelOptions`; built with `ModelRequest::new(messages)` and `with_system`, `with_tools`, `with_options`.
    `ModelOptions` (`#[non_exhaustive]`, `Default`): `max_tokens`, `temperature`, `stop_sequences`. Provider-specific
    options (thinking budget) come with their provider.
  - `complete(model, request, cancel) -> Result<Completion>` collects a stream into `Completion { message,
    stop_reason, usage }`: the non-streaming call is a thin wrapper, as the architecture says. A stream that ends
    without `MessageFinished` is a provider error.
  - `ScriptedModel::new(turns)`: each call plays the next `Turn`; an exhausted script is an error. A `Turn` is a list
    of steps (event, delay, error) built with `Turn::new().event(..).delay(..).error(..)`, with shortcuts
    `Turn::text(text)` and `Turn::tool_call(id, name, input)` that emit the deltas and a matching `MessageFinished`.
    `requests()` returns the requests it received, for assertions. Delays use `tokio::time`, so tests run with paused
    time and stay instant and deterministic.
  - New dependencies: `futures-core` (the `Stream` trait), `futures-util` (stream combinators, no default features),
    `tokio` (`time`, `macros` for `select!`), `tokio-util` (`CancellationToken`, re-exported).

### [x] 2.2 OpenAI-compatible provider (feature `openai`) (2026-11-12)
Chat Completions streaming over SSE: text, tool calls (with streamed arguments), usage, errors and retry on 429/5xx with
backoff and a limit. Base URL, key, model and extra headers are configuration.
- **Look:** Go `internal/providers/client.go`, `circuit_breaker.go`; Wayland `crates/wcore-providers/src` (OpenAI).
- **Exit:** decoding tests against recorded SSE fixtures (including split chunks and malformed lines); one opt-in live test.
- **Design:**
  - Module `seshat_model::openai` behind the feature `openai` (off by default). `OpenAiConfig { base_url, api_key,
    model, headers, max_tokens_field, retry, connect_timeout, idle_timeout }` built with `OpenAiConfig::new(base_url,
    model)` and setters; `OpenAiModel::new(config) -> Result<Self>` implements `Model`. Provider differences are
    configuration, never a test on the URL: `max_tokens_field` is `max_tokens` by default (`max_completion_tokens` for
    OpenAI's reasoning models).
  - Request mapping (a pure function, unit-tested): `system` becomes the first `system` message; a user message's tool
    results become `tool` messages placed first, their images (the API takes none in a `tool` message) follow in a user
    message; text and images become a string or `text` / `image_url` parts (base64 as a `data:` URL); assistant text and
    tool uses become `content` and `tool_calls` (arguments as a JSON string); thinking blocks are not sent back (the
    Chat Completions API has no field for them). `stream: true` with `stream_options.include_usage`.
  - SSE decoding (pure, unit-tested): bytes are buffered and split on line ends (LF or CRLF), so chunks split anywhere,
    even inside a UTF-8 character, decode the same; `data:` lines are payloads, comments and other fields are ignored,
    `[DONE]` ends the stream. A payload that is not JSON is a provider error: the stream is corrupt.
  - Chunk decoding (pure, tested against fixtures): `delta.content` gives text deltas; `delta.reasoning_content` or
    `delta.reasoning` (DeepSeek, GLM, OpenRouter, vLLM) give thinking deltas; `delta.tool_calls` are tracked by `index`,
    giving `ToolCallStarted` once id and name are known, then `ToolCallInputDelta`; empty strings are skipped. A chunk
    with `error` is a provider error. Usage: `prompt_tokens` minus `prompt_tokens_details.cached_tokens` is the uncached
    input, the cached part is the cache read. At `[DONE]`, or a clean end after a `finish_reason`, each tool call gets
    `ToolCallReady` (empty arguments are `{}`; arguments that do not parse are kept as a JSON string, so the tool layer
    rejects them and the model hears why) and the stream ends with `MessageFinished`. A stream that ends with neither is
    a provider error. Stop reason: any tool call gives `ToolUse` (some servers say `stop` with tool calls), `length`
    gives `MaxTokens`, `content_filter` gives `Refusal`, anything else `EndTurn`.
  - HTTP: `POST {base_url}/chat/completions`, bearer key when set, extra headers. Retries only before the first byte of
    the stream, on connection failures and on 408, 429, 500, 502, 503, 504, 529, with exponential backoff (`RetryPolicy
    { max_retries: 3, initial_delay: 1 s, max_delay: 30 s }`, a `Retry-After` in seconds wins, capped by `max_delay`).
    Other statuses fail at once with the status and the body's error message. A stream silent for `idle_timeout`
    (120 s) is a provider error. Cancellation is honoured while connecting, waiting to retry and reading.
  - Tests: the decoders are unit-tested, including the recorded GLM tool-call stream of the Go runtime
    (`internal/providers/testdata/zai_tool_stream.sse`) and hand-written streams in the documented format; the HTTP part
    against a local test server (retry then success, no retry on 400, retry limit, cancellation); one live test,
    ignored by default, reading `SESHAT_LIVE_OPENAI_BASE_URL`, `_API_KEY` and `_MODEL`.
  - New dependencies (optional, feature `openai`): `reqwest` 0.12 (no default features; `rustls-tls-native-roots`,
    `stream`, `http2`: TLS without OpenSSL, the OS trust store as the Go runtime uses), `serde` (wire types), `bytes`.
    No jitter on backoff yet (it would need a random source); revisit if many clients share a key.

### [x] 2.3 Anthropic provider (feature `anthropic`) (2026-11-12)
Messages API streaming: text, thinking, tool use, cache usage, errors and retries.
- **Look:** Go `internal/providers/client_anthropic.go`; Wayland `crates/wcore-providers/src` (Anthropic).
- **Exit:** same as 2.2.
- **Design:**
  - The HTTP layer of 2.2 becomes shared (`seshat_model::http`, private, built with either feature): SSE decoding,
    connection with retries, idle timeout, cancellation and the error body. A provider brings only its body builder and
    a chunk decoder behind a small `Decoder` trait (`push` a payload, `finish` at the end). `RetryPolicy` moves to the
    crate root (`seshat_model::RetryPolicy`), since both providers take it.
  - Module `seshat_model::anthropic` behind the feature `anthropic`. `AnthropicConfig { base_url, model, api_key, auth,
    version, headers, default_max_tokens, thinking_budget, prompt_cache, retry, connect_timeout, idle_timeout }`:
    `auth` is `XApiKey` (default) or `Bearer` for compatible hosts; `version` is the `anthropic-version` header
    (`2023-06-01`); `default_max_tokens` (8192) fills the field the API requires when the request sets none;
    `thinking_budget` enables extended thinking.
  - Request mapping: `system` becomes a text block list; text, image (base64 or URL), tool use, tool result (text and
    image parts, `is_error`) and thinking blocks map one to one. In a user message, tool results go first, as the API
    requires. Empty text blocks are dropped (the API rejects them). A thinking block is sent back only with its
    signature (`provider_data.signature`); a redacted one (`provider_data.redacted_data`) goes back as
    `redacted_thinking`; one without either is dropped.
  - Prompt cache (`prompt_cache`, on by default): `cache_control: ephemeral` on the system prompt, on the last tool and
    on the last block of the last message, so each turn reuses the prefix the previous one wrote. Three of the four
    breakpoints the API allows.
  - Stream decoding: `message_start` gives the input usage, `content_block_start` opens a block by index (text, tool
    use with `ToolCallStarted`, thinking, redacted thinking), `content_block_delta` gives text, thinking, signature and
    `partial_json` (as `ToolCallInputDelta`), `content_block_stop` parses a tool's arguments (`ToolCallReady`, same
    rules as 2.2), `message_delta` gives the stop reason and the output usage, `message_stop` ends the message with
    `MessageFinished`, `ping` is skipped and `error` is a provider error. A stream that ends before `message_stop` is a
    provider error. Usage: `input_tokens` is already the uncached input; `cache_read_input_tokens` and
    `cache_creation_input_tokens` are the cache read and write. Stop reasons: `end_turn`, `tool_use`, `max_tokens`,
    `stop_sequence`, `refusal` map to theirs; `model_context_window_exceeded` to `MaxTokens`; anything else
    (`pause_turn`) to `EndTurn`.
  - HTTP: `POST {base_url}/messages`; same retries as 2.2 (529 is the API's "overloaded").
  - Tests as in 2.2: decoders against fixtures written in the documented event format (no recording exists in the Go
    runtime), split at every size; HTTP against the local test server, shared with 2.2; one ignored live test reading
    `SESHAT_LIVE_ANTHROPIC_BASE_URL`, `_API_KEY` and `_MODEL`.
  - No new dependency: the feature uses the ones of `openai`.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 2.3 | `seshat_model::anthropic` (feature `anthropic`): `AnthropicConfig` (`x-api-key` or bearer, version header, default token limit, thinking budget, prompt cache on by default), `AnthropicModel`. The HTTP layer of 2.2 moved to a private `http` module shared by both providers (`Transport`, `Decoder` trait, `RetryPolicy` now at the crate root); the 2.2 tests pass unchanged. Lesson: a `Reader` borrowed across an `await` made the stream non-`Send` because the response body is not `Sync`, so the connection code lives on `Transport`, which holds no part of the response. Signed and redacted thinking round-trip through `provider_data`; unsigned thinking is dropped. 14 unit tests (two fixtures, hand-written from the documented format since the Go runtime has no recording, split at every size) and 5 HTTP tests; the live test is written and not run. 90 tests pass in the workspace with all features; each feature also builds and passes alone. Phase 2 complete. |
| 2026-11-12 | 2.2 | `seshat_model::openai` (feature `openai`): `OpenAiConfig` (key redacted from `Debug`), `RetryPolicy`, `MaxTokensField`, `OpenAiModel`. Body built by borrowing the request; SSE decoder that scans each byte once; chunk decoder for text, `reasoning_content` / `reasoning`, tool calls by index, cached usage. 23 unit tests (every fixture decodes the same when split every 1, 2, 3, 7 and 64 bytes) and 7 HTTP tests against a local server; the live test is written but has not been run yet. Fixtures: `glm_tool_call.sse` is the GLM recording of the Go runtime; `text_with_reasoning.sse` and `parallel_tool_calls.sse` are hand-written in the documented format, so a live recording should replace or join them. `*.sse` are `-text` in `.gitattributes` to keep their CRLF bytes. TLS is rustls with ring: no OpenSSL. A refused local connection takes about 2 s on Windows, so that test is the slow one. |
| 2026-11-12 | 2.1 | New crate `seshat-model`: the object-safe `Model` trait (borrowed request, boxed `'static` stream, cancel token), `ModelRequest` / `ModelOptions`, `complete` (collects a stream into a `Completion`), and `ScriptedModel` with `Turn` (events, delays, errors; `text` and `tool_call` shortcuts; recorded requests). Ten tests with paused tokio time, among them an error mid-stream, cancellation interrupting a delay and cancellation before start; two doc examples. New dependencies: `futures-core`, `futures-util` (no default features), `tokio` (`time`, `macros`), `tokio-util`. |
