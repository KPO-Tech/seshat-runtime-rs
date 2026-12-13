## Phase 15 — Local models from Hugging Face, and the crates for the other model kinds

Started 2026-11-15. The owner's brief: llama.cpp and vLLM beside Ollama (done in phase 13, 13.5 and 13.6), a way to
download models, quantised ones above all (GGUF), and, later, providers for images, audio and embeddings.

### Decision: how the crates are named and cut (2026-11-15)

- **One prefix, `seshat-`, for every crate.** One name to find them by, the one convention of the Rust ecosystem
  (`tokio-*`, `aws-sdk-*`), and nothing to squat on crates.io under several prefixes. The *family* is told by the second
  word, which names a **capability**, not a vendor: `seshat-model` (chat), `seshat-egress`, `seshat-download`,
  `seshat-local` (engines on this machine).
- **No catch-all `seshat-providers`.** A provider is an implementation of a capability trait; putting them all in one
  crate would build every provider for whoever needs one, and mix traits that have nothing in common. Providers stay in
  the crate of their capability, one module and one Cargo feature each (as `openai`, `anthropic`, `gemini`, `codex` in
  `seshat-model`).
- **New capability, new crate, when it comes**: `seshat-media` for images, speech and transcription (a trait per
  capability, providers behind features), `seshat-embed` for embeddings and reranking. Each is created by the step
  that needs it, not before. A `llm-` or other prefix is not used.
- **`seshat-download` is generic** (resume, checksum, progress, through the egress client) and knows nothing of Hugging
  Face. The Hugging Face side (search, files by quantisation, fit to memory) is a module of `seshat-local`, because it
  is about local models.

### [x] 15.1 `seshat-download` (2026-11-15)

`Downloader::start(DownloadRequest) -> Download`, a stream of `Progress` (`Started`, `Bytes`, `Verifying`, `Done`).
Writes `<dest>.part`, renames when complete and verified. A stopped or cut download keeps the `.part` file and the next
one asks for the rest with `Range`; a server that ignores `Range` restarts the file; a 416 means the part may already be
whole, and the checksum decides. A SHA-256 that differs deletes the file. A bearer token for gated files. Every request and
redirect goes through `EgressClient`. 6 tests against a fake server (verified download, resume, no-`Range` server,
wrong checksum, 404, cancel) and a doctest; fmt, clippy `-D warnings` and doc checked; full `cargo xtask check` not run
(GPUI is heavy). Not done: a free-disk-space check before starting, several files at once, a speed limit.

### [x] 15.2 Hugging Face source (2026-11-15)

`seshat_local::huggingface` (feature `huggingface`, which pulls in `seshat-download`): `HubClient::search` (repositories
with GGUF files, most downloaded first, `gated` flag), `variants(repo)` (the GGUF files of a repository grouped by
quantisation: split files `-00001-of-0000N` joined and the first part is the entry file, weights smallest first, the
`mmproj` vision projectors last, each file with the SHA-256 the Hub gives as the LFS `oid`), `requests(variant, dir)`
(the `DownloadRequest`s, to `<dir>/<owner>--<name>/<path>`, checksummed, with the token), `quantisation_of(path)` (names
and folders, `Q4_K_M` before `Q4_K`, case-insensitive) and `fit(size, available)` (`Fits` with a rough margin of 10 % and
512 MiB for the context, `Tight`, `TooBig`). A gated repository is `Auth` with the way out in the message, a missing one
`InvalidInput`. 5 tests against a fake Hub and **one live test against the real Hub** (`SESHAT_LIVE_HF=1`: search, the
tree of `unsloth/gemma-3-4b-it-GGUF`, Q4_K_M with its 64-character checksum, a projector), which passed; the answers' shapes
were read from the real API. Not done: reading the memory of this machine (the host gives `available`), tree pages past a
thousand files, the model cards, the real download of a multi-gigabyte file from the Hub (the downloader was tested on a
fake server only).

### [x] 15.3 The host: the local engines, and the downloads from the UI (in a, b, c) (2026-11-16)

- **[x] 15.3a Engines as providers (2026-11-15).** llama.cpp and vLLM are offered with the other main providers (no
  key, `http://localhost:8080/v1` and `:8000/v1`, kind `OpenAi`, set up like Ollama), and `Host::local_engines()` asks
  Ollama, llama.cpp and vLLM at once whether they answer (at the address of their provider when there is one, else the
  default) and which models they hold; `GET /local/engines` gives it to the pages. One serve test (offered, set up
  without a key, `running` with the model listed); the main providers' test updated. No logo yet for llama.cpp and vLLM
  (the set has none): they take the drawn icon. Not done: the engines' models in the picker and the Models page
  (the models of such a provider come from its own `/v1/models` through the existing sync).
- **[x] 15.3b Downloads in the host (2026-11-16).** `seshat-host`: `search_models`, `model_variants` (each variant
  with `fit` against the free RAM), `start_model_download(repo, quantisation, projector)` (background task, files one
  after the other, resumed from the `.part` files, same-files download returned as it is, free-disk check with a 1 GiB
  margin), `downloads()`, `cancel_download(id)`, `machine()` (RAM and disk of the models folder, read with `sysinfo`),
  the `models_dir` setting (default `<data>/models`) and the Hugging Face token kept in the secrets, never given back.
  `seshat-serve`: `GET /local/machine`, `GET|PUT /local/settings`, `GET /local/models/search`, `GET
  /local/models/variants`, `GET|POST /local/downloads`, `DELETE /local/downloads/{id}`. Progress is **polled** (the page
  asks for the list again) rather than pushed on the event stream: simpler and it survives a page that reloads. A refused
  Hub token is a 403, not a 401, so the page does not take it for the end of its own session. 2 serve tests against a fake
  Hub (search, variants and fit, a verified download followed to its end, the projector, refusals) and fmt, clippy and doc
  checked. Not done: the graphics card's memory (the fit is against RAM only), a speed limit, downloads that survive a
  restart of the host (the partial files do; the list does not), the cancel path has no test of its own.
  Fixed on the way: the `models` listing shape is Gemini's only (a regression from the Gemini step, caught by the full
  test run of the touched crates).
- **[x] 15.3c The page (2026-11-16).** A new Settings page, "Local models" (`components/config/local/`, section
  `local-models` under AI runtime, English and French): the engines and whether they answer with their models, this
  machine (free and total memory, free disk, the models folder, the Hugging Face token), a search of Hugging Face with the
  quantisations of a repository (size and fits / tight / too big), a download button, and the list of downloads with a
  progress bar and cancel, polled every second while one runs. Checked: typecheck, the JSON catalogues parse, and the routes
  against the **real** stack (host started on a port, real Ollama 0.40.16 with its three models listed, real memory and disk,
  real Hub search and variants of `unsloth/gemma-3-4b-it-GGUF` with `UD-IQ1_S` read as `IQ1_S`). **Not checked: the page
  itself in the window, and a real multi-gigabyte download.** Not done: using a downloaded model (starting `llama-server` on
  it, or importing it into Ollama), the models of these engines in the chat picker, session titles on a local model, a logo
  for llama.cpp and vLLM.

### [x] 15.4 Use a downloaded model, the graphics card, and the page redone (2026-11-16)

- **Graphics card.** `Host::gpus()` reads NVIDIA cards with `nvidia-smi` (name, total and free memory); on Windows other cards
  are listed by name only; nothing else is guessed. The variants now carry `gpu_fit` beside the RAM `fit`, and the page says
  where a model would run (on the card, card plus RAM, on the processor, too big). Real machine: a GTX 1650 Ti, 4.3 GB.
- **Into Ollama.** `OllamaEngine::import` uploads the GGUF as a blob (skipped if Ollama already has it) and creates the model
  (`/api/create` with `files`); the host runs it in the background (`POST /local/downloads/{id}/import`, `GET /local/imports`).
  Checked for real against the real Ollama 0.40.16: a 105 MB SmolLM2 was downloaded from the Hub, imported and answered a
  prompt; the test model was deleted from Ollama afterwards. One fake-server test.
- **llama.cpp.** `Host::start_llama_server` starts `llama-server -m <file> --host 127.0.0.1 --port 8080 --jinja` as a child
  of the host (all layers to the card when the model fits it), sets up the `llamacpp` provider on that port, `GET|POST|DELETE
  /local/server` for its state, `llama_server_path` as a setting; the process is stopped when the host is dropped.
  **Not tried with a real `llama-server`** (none installed here): only the "not found" message was checked.
- **The page** was redone: hardware tiles with meters, engine cards with a live status dot, a search with suggestions and
  repository cards, a quantisation table with size bars and where each runs, downloads with progress, speed and time left
  and the "Use in Ollama" / "Run with llama.cpp" actions, and the settings at the end. Seen in a browser against the real host
  (screenshots of the page, the search results, the quantisation table, a download in progress); not yet in the Tauri window.
- Quantisation names: `_L`, `_XL` and `Q4_0_4_4` families no longer collapse into their base name.
- Not done: the engines' models in the chat picker (a model imported into Ollama is listed there by the existing sync; the
  llama.cpp one by the provider's `/v1/models`: not checked in the chat), session titles on a local model, a logo for llama.cpp
  and vLLM, the models of the page in a lighter theme, a download list that survives a restart of the host.

### [x] 15.5 Install llama.cpp in one click (2026-11-16)

`seshat_local::install` (feature `install`) reads the GitHub releases of ggml-org/llama.cpp (the newest with builds: they
are pre-releases cut per commit), offers the builds that suit a machine and recommends one: CUDA (program + CUDA runtime) for
an NVIDIA card, **the newest CUDA not newer than the driver's** and not CUDA 13 for a card below compute 7.5, else Vulkan, else
the processor build, Metal on a Mac. It unpacks a zip or a tar.gz without ever writing outside the folder (a path that climbs
out is refused; tested). The host (`installer.rs`) downloads with `seshat-download` (SHA-256 from GitHub's `digest`),
unpacks into `<data>/engines/llama.cpp/<tag>-<build>/`, runs `llama-server --list-devices`, remembers the build in
`engines/llama.cpp/current` and removes the archives and older builds. Routes: `GET /local/install/plan`, `GET|POST|DELETE
/local/install`. The page offers it on the llama.cpp card (the recommended build marked, the others one click away, a
progress bar). Also: the processor's name, cores and threads and the card's driver, compute capability and CUDA version on
the hardware tiles; real logos for llama.cpp, vLLM, Hugging Face and Z.ai.

Checked for real on this machine (i7-10750H, GTX 1650 Ti, driver CUDA 13.0, Windows): the plan, a 630 MB then a 711 MB
download from GitHub, the unpacking, then a model started **through the app** with the installed `llama-server`, which
answered a chat request. **Found by testing:** the CUDA 13.5 build does not run on a driver that supports only CUDA 13.0
("the provided PTX was compiled with an unsupported toolchain"), contrary to what I assumed: the rule is now "not newer than
the driver", and `--list-devices` cannot see that kind of failure (it shows at the first start, with the log's last lines in
the error). Not done: uninstalling from the page, a check with a tiny model after the install, installing a newer release
over an older one with a choice, **vLLM**: it is a Python server for Linux and an NVIDIA card (not Windows), so the card says
so and gives the one command instead of pretending; a Linux one-click (a virtual environment and `pip install vllm`, several
gigabytes) is possible and not done because it could not be tried here.

**Follow-up (2026-11-16).** The host remembers the model llama-server ran last (`llama_last_model`) and starts it again with
the host when `llama-server` is installed (`autostart_llama_server`, called by `serve`; on unless `llama_autostart` is turned
off, a toggle on the page); `POST /local/server/restart` and a "Restart" button replace "Install again" once it is installed
("Install another build" stays as a small link). The engine cards are smaller (236 px). One host test; the start with the
host and the restart were **not tried with a real llama-server**.

### [x] 15.7 One Models section: Defaults and Downloaded (design 2026-11-16)

The Local models page becomes part of Models, as Documents has its Overview and Scanned pages tabs.

**Defaults tab** (first): the default model and the catalogues as now; above them the machine (graphics card, memory, disk);
then the engines. An engine card shows only facts (running or not, address, version, how many models, the build for
llama.cpp, install/restart/stop). Clicking a card opens the list of the models that engine holds, under the cards, with
what can be done there (run on llama.cpp, delete). No model names inside the cards: they stay small and all three the same.

**Downloaded tab**: one list of every model on this machine, whatever the engine, each row with its origin (Hugging Face
repository, Ollama library, imported, title model), engine, size, quantisation, family, context, kind (chat, embedding,
vision, audio) when known, and the actions: delete, run (llama.cpp), use as a provider model. Below it: find a model on
Hugging Face (what is there now), the downloads in progress, and **Ollama pull** by name with a progress bar (the pull
stream already exists in `seshat-local`; what is missing is delete and show).

**What the host needs** (in this order, each a step with its own tests):
- 15.7a **Done (2026-11-16)** Ollama: delete (`DELETE /api/delete`) and show (`POST /api/show`: family, parameter size, quantisation, context
  length, capabilities) in `seshat-local`; a pull registry in the host like the downloads, with progress.
- 15.7b **Done (2026-11-16)** One list `GET /api/v1/local/models` that merges Ollama (with show), the GGUF files of the models folder (origin from
  the downloads registry, quantisation from the name, context read from the GGUF header), and the title models marked as such;
  `DELETE /api/v1/local/models/{id}` (Ollama delete, or the file; refuses a model that llama.cpp is running).
- 15.7c **Done (2026-11-16)** The page: tabs inside Models, cards as facts, the engine list on click, the Downloaded tab; the Local models entry
  leaves the sidebar. Translations en/fr, texts as short as English.
- Not decided: whether models in Ollama and the same GGUF in the models folder are shown twice (an import copies the file
  into Ollama: the list should say it is the same model). Proposal: one row, two engines.

### [x] 15.7d An Overview tab in Models (2026-11-17)

Asked by the owner after trying the page: the machine and the engines are about this computer, the default model and the
catalogues about what conversations use, and one tab mixed them. Models now opens on **Overview** (graphics card, memory,
disk, the engine cards and the list of an engine's models), then **Defaults** (the default model, custom models, the
catalogues), then **Downloaded**, which now starts with where to get models (Hugging Face, then the Ollama library), the
downloads they start, then the models on this machine and the settings, each section with a small icon. No change to
what each part does. Checked: `tsc`, the JSON catalogues parse; seen in the window by the owner.

### [x] 15.8 Local models in the chat picker (2026-11-16)

- The `llamacpp` provider lists every GGUF file of the models folder, by file name, with the context read from its header:
  a downloaded model can be chosen before the server runs it. The model a server reported (a path) is kept when it is not a
  file of the folder.
- When a chat asks for one, the host starts `llama-server` on it (or moves the one it runs to it, on the same port) and waits
  until it has loaded. A server this host did not start but that answers on the port is left alone: it is not ours to replace.
- The other servers on this machine (Ollama, vLLM) are asked for their list every time, so a model pulled or deleted shows in the
  picker at once. Measured: a chat on a model that was not running switched the server in about 3 s and streamed the answer.
- Known: a title model (Chat Titles, Little Titles) refuses a normal conversation (its template takes one message): it is in the
  list, and the turn ends in error with no message for the person. Marking them "titles only" in the picker, and showing the
  error of a turn that stops, are for later. A `llama-server` is left running when the host is killed (Windows): a job object
  would stop it with the host.

### [ ] 15.6 Later: images, audio, embeddings

Not before the chat picker and the titles use the local models. `seshat-media` and `seshat-embed` are created by the first
provider that needs them.

## Journal

- 2026-11-16 (15.7c): the engines are probed with a 0.7 s connect wait on this machine's addresses: a closed port on the
  loopback takes about 2 s to be refused on Windows, and every page that asked waited for the slowest of the three.

| Date | Step | What happened |
| --- | --- | --- |
| 2026-11-15 | 15.0 | Naming and cut of the crates decided (above). |
| 2026-11-15 | 15.1 | `seshat-download` written and tested (above). |
| 2026-11-15 | 15.2 | Hugging Face source in `seshat-local`; fmt and clippy `-D warnings` on the feature combinations, 5 fake-Hub tests and the live test pass; full `cargo xtask check` not run (GPUI is heavy). |
| 2026-11-15 | 15.3a | Engines offered as providers; `Host::local_engines` and `GET /local/engines`; tests and clippy `-D warnings` on host and serve; full `cargo xtask check` not run (GPUI is heavy). |
| 2026-11-16 | 15.3b | Downloads in the host and their routes; fix of the model-listing shape for non-Gemini providers; tests of host, serve, model, local, catalog, download and cli pass, clippy `-D warnings` clean; full `cargo xtask check` not run (GPUI is heavy). |
| 2026-11-16 | 15.3c | The "Local models" settings page; routes checked against the real host, Ollama and Hub; the page not yet seen in the window. |
| 2026-11-16 | 15.4 | Graphics card detection and fit, import into Ollama (checked for real), llama-server start (not tried with a real binary), the Local models page redone and seen in a browser; tests and clippy `-D warnings` on the touched crates; full `cargo xtask check` not run (GPUI is heavy). |
| 2026-11-16 | 15.5 | Install llama.cpp in one click (checked for real, with a model served and answering), processor and card details, real logos; tests and clippy `-D warnings` on the touched crates; full `cargo xtask check` not run (GPUI is heavy). |
| 2026-11-16 | 15.5b | Restart and start-with-the-host for llama-server, smaller engine cards; tests and clippy `-D warnings` on host and serve. |
