# 0006 — Local models: a `seshat-local` crate with a thin client of our own

- **Status:** accepted
- **Date:** 2026-11-14

## Context

Local models make real tests cheap and keep data on the machine. We want one module, shared by this runtime,
seshat-code and SeshatOS, that finds, describes, downloads and runs local models. Ollama is first; llama.cpp
(`llama-server`) and vLLM must be able to follow. The Go runtime (`../../seshat/seshat-runtime/internal/providers`) already has
Ollama chat and streaming (`client_ollama.go`), model listing with `/api/tags` and `/api/show` (context window, output
limit, an embedding-model heuristic) and a health probe (`fetch.go`, `discovery.go`). It has no loaded-models view
(`/api/ps`), no pull with progress, no load or unload, no capability classes, and no embeddings.

## `ollama-rs` was checked and not taken

MIT, version 0.3.6, streaming, tool calls, embeddings and model management. But every request must go through
`seshat-egress`, and clippy bans other client builders. `ollama-rs` only accepts a bare `reqwest::Client`, while our
policy check lives in `EgressRequest::send`, not in the client: its requests and redirects would skip the policy. It also
brings its own message and tool types that we would convert back and forth, and one more `reqwest` version to keep
aligned. Ollama's REST API is small (about eight endpoints), so a client of our own costs little.

## Decision

1. A new crate `seshat-local`. It depends on `seshat-model` (not the reverse) and sends every request through
   `EgressClient`. The default `EgressClient::new` is used, not `public_only`: the engines are on `localhost`.
2. One engine per module, each behind a Cargo feature (`ollama`, `llamacpp`, `vllm`), none on by default.
3. `llama-server` and vLLM speak the OpenAI API: their `Model` reuses `seshat_model::openai`. Only Ollama needs its own
   chat client (its stream is NDJSON).
4. Types of the engines' APIs stay private to their module. What the crate exposes is normalised:
   - `LocalModel { name, family, architecture, parameters, quantisation, size, context_max, context_set,
     embedding_size, memory, capabilities }`, every field optional but the name;
   - `Capability` flags: text, vision, audio in, audio out, embeddings, tools, reasoning (a model has several);
   - `LocalEngine` trait: `detect`, `installed`, `loaded`, `describe`, `model`;
   - `ModelManager` trait for what only some engines do: `pull` (a stream of progress events), `load`, `unload`.
     An engine without it (vLLM serves the model it was started with) answers `Unsupported`, never panics.
5. What each engine gives, to confirm against its docs at 13.2/13.3: Ollama `/api/tags`, `/api/ps`, `/api/show`,
   `/api/pull`, `/api/chat`, `/api/embed`, `/api/delete`; vLLM `/v1/models` (with `max_model_len`); llama.cpp `/health`,
   `/props`, `/slots`, `/v1/models` (router-mode load and unload to check).
6. Capabilities come from the engine's own field when it has one (`/api/show` `capabilities`), otherwise from model
   info and family.

## Consequences

- No new dependency beyond what `seshat-model` has; the Go code is the reference for chat and streaming edge cases.
- We keep the Ollama types in step with the API ourselves; recorded real answers in the tests catch drift.
- `seshat-model` stays free of engine-specific code; the CLI and seshat-code depend on `seshat-local` through a feature.
- Order of work: Ollama first (13.2 to 13.4), then llama.cpp and vLLM as their own steps once the trait has met a second
  engine, so the trait is shaped by two real cases, not guessed from one.
