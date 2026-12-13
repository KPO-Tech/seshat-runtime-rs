## Phase 13 — Local models (Ollama)

Asked by the owner on 2026-11-14, to be done **before 12.3b** (the look of seshat-code): local models make real tests
cheap. The goal is a reusable module for this runtime, seshat-code and SeshatOS that finds, describes, downloads and runs
local models, with a normalisation layer so other local engines can be added later. Use an existing crate (`ollama-rs`)
rather than rewriting Ollama's API, if it passes the checks below.

Owner's brief (summary): detect Ollama and check it answers; list installed models and those loaded in memory; read
each model's name, family, architecture, parameters, size on disk, quantisation, maximum and configured context,
embedding size, RAM/VRAM use; classify capabilities (text, vision, audio in and out, multimodal/omni, embeddings, tool
calling, reasoning; a model may have several); search and download models with progress; load, preload and unload;
chat and generation streamed, tool calling, embeddings, inference options such as the context size.

### [x] 13.1 The decision and the design (2026-11-14)
An ADR (the next free number; 0005 is the design system of seshat-code): a new crate (name to choose, e.g. `seshat-local`) and how it relates to `seshat-model`'s `Model` trait.
- **Check `ollama-rs` first:** licence, maintenance, whether it streams, tool calls and embeddings, and whether it can
  use our HTTP client: every request must go through `seshat-egress` (clippy bans other client builders). If it cannot
  take our client, decide between wrapping it behind the egress policy, or a thin client of our own on the parts we
  use (Ollama's REST API is small).
- **Normalisation:** `LocalModel { name, family, architecture, parameters, quantisation, size, context_max,
  context_set, embedding_size, memory, capabilities }`, `Capability` flags, a `LocalEngine` trait so LM Studio or
  llama.cpp's server can follow.
- **Decided (2026-11-14, [ADR 0006](../decisions/0006-seshat-local-engines.md)):** `ollama-rs` is not taken (it accepts a
  bare `reqwest::Client`, our egress check lives in `EgressRequest::send`). New crate `seshat-local` over `seshat-model`
  and `EgressClient`, one feature per engine (`ollama`, `llamacpp`, `vllm`). llama.cpp and vLLM speak the OpenAI API, so
  their `Model` reuses `seshat_model::openai`; Ollama has its own chat (NDJSON). `LocalEngine` (detect, installed,
  loaded, describe, model) and `ModelManager` (pull, load, unload; `Unsupported` for an engine without it). Ollama first
  (13.2 to 13.4); llama.cpp and vLLM as later steps once a second engine has shaped the trait.
- **Look:** Go `internal/providers` (any Ollama code there), Ollama's API docs (`/api/tags`, `/api/ps`, `/api/show`,
  `/api/pull`, `/api/chat`, `/api/embed`), `ollama-rs` sources.

### [x] 13.2 Discovery and metadata (2026-11-14)
Ollama found (default `http://localhost:11434`, or the configured address), installed and loaded models listed, their
metadata read and normalised, capabilities classified (from `/api/show` capabilities when present, else from the model
info and family).
- **Exit:** tests against a local fake server (recorded answers of the real API); a live test with
  `SESHAT_LIVE_TESTS=1` on the owner's machine.

### [x] 13.3 Model management (2026-11-14)
Search, download with progress (a stream of events), load, preload, unload, state.
- **Exit:** tests with the fake server (a pull streamed, an unload); a real pull of a small model in a live test.

### [x] 13.4 Inference (2026-11-14)
Split on 2026-11-14 into three lots, each with its own check: **13.4a** the `Model` and the embeddings in
`seshat-local`; **13.4b** `--provider ollama` in the CLI and the configuration file; **13.4c** the model picker of
seshat-code fed from the installed list.
- **Exit:** the agent's scripted tests unchanged; a live run of `seshat-rs --provider ollama` reading a file with a
  local model, written in the journal.
- **13.4a, done (2026-11-14):** `OllamaModel` implements `seshat_model::Model` over the native `/api/chat` (not the
  OpenAI-compatible `/v1`, which cannot set `num_ctx`). `OllamaOptions { num_ctx, keep_alive, think, idle_timeout }`.
  Tool calls arrive whole (Ollama sends the arguments as an object), so each is a `ToolCallStarted` then a
  `ToolCallReady`; thinking is a `ThinkingDelta`; the usage is `prompt_eval_count` and `eval_count`; `done_reason`
  `length` is `MaxTokens`. History goes back as Ollama wants it: a tool result is a `tool` message with the `tool_name` of
  the call it answers, images are base64 (a URL is refused), thinking is kept. `OllamaEngine::embed` for `/api/embed`.
  The NDJSON line reader of 13.3 became `ollama::ndjson`, shared, with an idle timeout.
- **13.4b, done (2026-11-14):** `--provider ollama` (and `provider = "ollama"` in the file), the address from `--base-url`, else
  `OLLAMA_HOST` (through `resolve_url`), else `http://localhost:11434`; `--num-ctx` or `num_ctx` in the file; no key. No
  Cargo feature on the CLI (the roadmap said one): `seshat-local` adds no heavy dependency, so it is always there.
- **13.4c, done (2026-11-14):** the settings panel of seshat-code lists what Ollama really has, never a fixed list.
  `seshat-code` stays free of `seshat-local`: `ModelChoice` (name, tools, vision, reasoning, embeddings only, context,
  loaded) and `ListModels` (a callback like `SaveSettings`) are plain data, and the rules are in the headless
  `viewmodel` (order: models that chat first, tools first, loaded first, then name; an answer to an older request or to
  another provider is dropped; an embeddings-only model cannot be picked). The CLI builds `ListModels` from
  `OllamaEngine::installed` + `describe` (`seshat_cli::model_choices`); the window calls it on GPUI's background
  executor. The provider list gains `ollama`.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-14 | 13.1 | ADR 0006. `ollama-rs` 0.3.6 (MIT) streams, calls tools and embeds, but only takes a bare `reqwest::Client`, which would skip the egress policy (checked in `EgressRequest::send`) and brings its own message types: not taken. The Go runtime already has Ollama chat/stream, `/api/tags` + `/api/show` and a probe (`internal/providers/client_ollama.go`, `fetch.go`, `discovery.go`) but no `/api/ps`, pull, load/unload, capabilities or embeddings. Decision: crate `seshat-local`, a thin client of our own, engines behind features, llama.cpp and vLLM through the OpenAI module. |
| 2026-11-14 | 13.2 | New crate `seshat-local` (feature `ollama`; deps: egress, serde, a `reqwest` for header types only). `LocalModel`, `Capability`, `Memory`, the `LocalEngine` trait (boxed futures like the stores), and `OllamaEngine`: `detect` (`/api/version`, 3 s timeout), `installed` (`/api/tags`), `loaded` (`/api/ps`: memory, context set), `describe` (`/api/show` plus both listings for size and memory); `resolve_url` for `OLLAMA_HOST` (the caller reads the variable). Recorded from the real Ollama 0.40.16 into `tests/fixtures`: `/api/show` really lists `completion`, `vision`, `audio`, `speech`, `tools`, `thinking`, `embedding` (mapped to our seven classes; `insert` ignored); `lfm3-omni` has five of them; `context_length` of `/api/ps` is the loaded context (4096 while the model supports 262144); the embedding size of an embedding model is `embedding_length_out` (768), not `embedding_length` (512); `general.parameter_count` is exact where `parameter_size` is rounded ("271.00M"). Without a `capabilities` field the class is a guess from name and family (the Go heuristic) plus vision when a projector exists. 11 tests (fake server on the recorded answers, unreachable, denied by egress, unknown model, address), and the live one passed against this machine with `SESHAT_LIVE_TESTS=1`. Not done: no timeouts on `installed`/`describe` beyond the client's, capabilities of a listing are a guess. |
| 2026-11-14 | 13.3 | The `ModelManager` trait (`pull`, `load`, `unload`, `state`; a separate trait, so an engine without it, like vLLM, simply does not implement it) and its Ollama implementation. `pull` is a `'static` stream of `PullProgress { status, digest, total, completed }` over `/api/pull` (NDJSON cut into lines across chunk boundaries, an `{"error"}` line becomes an error item, a refusal before the start is the first item, a `CancellationToken` ends it with `Cancelled`; dropping it stops the download). `load` and `unload` set `keep_alive` through an empty `/api/generate`; checked on the real server: a model that only embeds answers 400 `does not support generate`, so both fall back to `/api/embed` with a one-character input (an empty input did not load it). A cold load of the 270M embedding model took about 11 s. 10 tests on the fake server (a line cut in two, error in the stream, refused pull, cancel, load with keep-alive, the embedding fallback, unknown model, unload, state) and a live one (pull of an installed model, load, state, unload) that passed here and left nothing loaded. Not done: **search**: Ollama's REST API has no search, ollama.com has no documented JSON one, so it stays out until we choose a source (scraping the site would also leave `localhost`, against the egress policy); a real download of a new model was not run (`SESHAT_LIVE_OLLAMA_PULL=<small model>` does it). |
| 2026-11-14 | 13.4a | `OllamaModel` (native `/api/chat`) and `OllamaEngine::embed`. Recorded from the real server into `tests/fixtures/chat_tool.ndjson`: a tool call comes whole with an `id` and `arguments` as an object, `done_reason` is `stop` even when the model called a tool (the stop reason is derived from the calls), `lfm3` thinks by default (hence `think: false` in the live test), and the final line carries `prompt_eval_count` and `eval_count`. 10 tests (the recorded answer, the request body with options, tools, images, history and `tool_name`, text split across chunks, `length`, a call without id or arguments, an error line, a missing model, a stream that stops early, a URL image refused, cancel, idle timeout, embeddings) on a fake server shared with the 13.3 tests (`tests/support`), and a live test (answer, tool call, embedding) that passed on `lfm3` and `embeddinggemma-2`. Not done: the CLI and the picker (13.4b, 13.4c); no retry, a local server is not rate limited. |
| 2026-11-14 | 13.4b | `seshat-rs --provider ollama --model <name> [--num-ctx n]`. Tests: the parsing (default address, `OLLAMA_HOST`, flag over variable, no key, `--num-ctx` bounds, the file's `num_ctx` and the flag over it) and the binary itself against a fake Ollama (answer on stdout, request carries the model, `num_ctx` 8192 and the agent's tools). Live, on this machine with `lfm3:latest` and `--num-ctx 8192`: the agent called `read_file` on a temporary `notes.txt` and answered with the word in it, 2 model calls, 5,151 tokens in, 81 out, 17 s (a cold load included); the model was unloaded after. A slip of mine worth keeping: a test server written from a Python-generated block had real newlines in `b"\r\n\r\n"`, so it never saw the end of the headers and the binary waited out the 5-minute idle timeout before failing: the idle timeout does its job. Not done: no model listing or `ollama list` command in the CLI; the picker (13.4c). |
| 2026-11-14 | 13.4c | The model picker. 7 headless tests in `apps/seshat-code/tests/models.rs` (ordering, summary text, request/answer matching, closing, picking, refusals), 2 in `seshat-cli/tests/models.rs` on the recorded real answers (embeddinggemma is embeddings-only, lfm3-omni has tools and vision, lfm3 has tools and reasoning and is the one loaded; an unreachable engine gives its message) and a live one that listed this machine's three models. Context is shown in thousands (`262k`, `128k`), not 1024s, after the first version showed `125k` for Ollama's 128000. Not checked: **the window itself**: I did not open it, so the layout of the new Installed models section (rows, Refresh, disabled embeddings rows) and the click-to-fill of the model field have to be checked by hand; the chosen model applies from the next start like the other settings (12.3c.2 still open: `seshat-rs code` needs a provider on the command line). Not done: no model picker in the composer yet (the panel only), a search of models to download. |
| 2026-11-15 | 13.5, 13.6 | The llama.cpp (`llama-server`) and vLLM engines in `seshat-local`, features `llamacpp` and `vllm`: `detect`, `installed`, `loaded`, `describe`, and `model()` through `seshat_model::openai`; an optional bearer key. llama.cpp reads `/health` (503 while loading is `Unavailable`), `/props` (build, `n_ctx`, vision and audio input) and the `meta` of `/v1/models`; vLLM reads `/version` and `max_model_len`. A server that serves one fixed model has no `ModelManager`, and `loaded` gives that model without a memory figure (the engines do not say). 6 tests against a fake server; answers are written from the documented shapes, **not recorded from a real server yet**. Not done: the host (providers, detection, picker), llama.cpp router mode (`/models/load`), Hugging Face as a source of models, title generation on a local model, image and audio. |
