## Phase 9 — Capabilities

### [x] 9.1 MCP client (`seshat-mcp`) (2026-11-13)
stdio and streamable HTTP; servers' tools become `Tool`s; timeouts, restarts, tool list changes.
- **Look:** Go `pkg/mcp`; Wayland `crates/wcore-mcp`.
- **Design:**
  - Crate `seshat-mcp`, features `stdio` and `http`. Layers: JSON-RPC 2.0 messages; a `Transport` trait (send one
    message, receive the next) with `StdioTransport` (a child process, one JSON message per line, lines that are not
    JSON skipped; killed on drop) and `HttpTransport` (Streamable HTTP: each message is a POST with
    `Accept: application/json, text/event-stream`; the answer is JSON or an SSE stream; `Mcp-Session-Id` and
    `MCP-Protocol-Version` are kept and sent back; no standing GET stream, so server notifications arrive only within
    answers); an in-memory pair for tests.
  - `McpClient::connect(transport, options)`: `initialize` (protocol `2025-06-18`, also accepting `2025-03-26` and
    `2024-11-05` answers), then `notifications/initialized`. A reader task routes answers to their requests by id,
    answers `ping`, refuses other server requests, and counts `notifications/tools/list_changed`. `list_tools` follows
    cursors. Each request has a timeout (default 60 s); a request cut by its timeout or its cancel token sends
    `notifications/cancelled`, and its error says the outcome is unknown.
  - `McpServer`: a name, a way to connect (a closure making the transport), the options, and the current client.
    A call that finds the connection closed reconnects first; a call cut by the connection closing is not repeated
    (it may have run), its error says the server restarts for the next call. `max_restarts` (default 3) bounds it.
  - `McpServer::tools()` turns the server's tools into `Tool`s named `mcp__<server>__<tool>` (characters outside
    `[A-Za-z0-9_-]` become `_`; a name over 64 characters is cut and ends with a hash of the full name). `readOnlyHint`
    becomes `read_only`. A result's text and images become the output, `structuredContent` its structured part,
    `isError` an error output. Tool list changes: `changes()` gives a `watch` that moves on each
    `list_changed`; the host calls `tools()` again and rebuilds its registry (an agent's tools are fixed per agent).

### [x] 9.2 Skills (`seshat-skills`) (2026-11-13)
`SKILL.md` folders: discovery, metadata, activation on demand, allowed tools.
- **Look:** Go `pkg/skills`; Wayland `crates/wcore-skills`.
- **Design:**
  - Crate `seshat-skills`. A skill is a folder holding `SKILL.md`: a `---` header, then the instructions. The header
    is read by a small parser of the YAML subset skill headers use (`key: value`, quoted strings, `[a, b]` and `- a`
    lists, `|` and `>` blocks); a nested mapping or anything else it cannot read makes that skill a problem, not a
    guess. Known keys: `name` (lowercase letters, digits and hyphens, at most 64; default: the folder's name),
    `description` (required, at most 1024 characters), `allowed-tools`, `disable-model-invocation`; the other
    top-level keys are kept as metadata.
  - `SkillSet::discover(roots)`: every `SKILL.md` up to three levels under each root, in name order. Only the header
    is kept; a skill found again under the same name is shadowed (the earlier root wins) and reported with the other
    problems (unreadable file, bad header, bad name, no description). `catalog()` is the text for the system
    prompt: each skill the model may start, with its description.
  - Activation on demand: `SkillSession` (one per conversation) gives the tool `skill` (`{ "name": string }`,
    read-only) that reads the skill's body when called and returns it with its folder and the files beside it, so
    the model reads them with its own tools. `disable-model-invocation` skills are not offered to the model; the
    host starts them with `SkillSession::activate`.
  - Allowed tools: the session's approver answers the calls the policy asks about. A call one of the active skills
    allows runs (`Approval::Once`); any other goes to the host's approver, or is denied when there is none. So
    `allowed-tools` only spares a question: it never lifts a deny rule or a read-only mode. Entries use the rule
    syntax of `permissions::Policy`, with the usual names mapped (`Read` to `read_file`, `Write`, `Edit`, `Bash`,
    `Grep`, `Glob`, `LS` to `list_dir`) and `Bash(git status:*)` read as `bash(git status *)`.

### [x] 9.3 Sandboxed execution (`seshat-sandbox`) (2026-11-13)
Bring the Seshat `sandboxd` work (`../../seshat/seshat-runtime/rust/sandboxd`, ADR 0001 and 0002 there) behind the process
helper: profiles, the level actually applied, violations reported, never a silent fallback to the host.
- **Look:** Wayland `crates/wcore-sandbox` for Linux/macOS backends.
- **Design:**
  - The confinement itself stays in `seshat-sandboxd` (its own process, its own reviewed `unsafe`, ADR 0001 there);
    this workspace forbids `unsafe` and does not copy it. New crate `seshat-sandbox` is the client of its protocol
    (`docs/sandboxd-protocol.md` there, major 1, minor 1): 4-byte big-endian length then JSON, frames of 8 MiB at
    most, output in base64, no field the sidecar does not know.
  - `seshat_tools::process::Executor`: where a `ProcessCommand` runs. `HostExecutor` is today's `run`; `Bash` takes
    one (`with_executor`), the host by default. Permissions decide before; the executor only runs, so a policy cannot
    skip the sandbox and the sandbox cannot skip a policy. `ProcessOutput` gains `violations` and a constructor.
  - `Sandbox::start(SandboxConfig)`: starts the sidecar (killed on drop), `hello` with the profile (`strict` or
    `project`, its capability SID and `deny_read` folders), reads `hello_ack`. The level it reports is the one
    applied; `none`, a major version that differs, or a level below `SandboxConfig::require` (default `degraded`)
    is an error: never a silent fallback to the host. `level()`, `capabilities()`, `degraded_reasons()` say what
    holds.
  - `Sandbox` is an `Executor`: one run at a time; the last argument is the script (`command`), the program and the
    others the `shell`; the environment sent is the command's resolved one (the sidecar inherits nothing); input on
    stdin is refused (not in the protocol); the timeout and the output limit go in `run`. A cancel sends `cancel` and
    waits for `exit`; a sidecar that dies or does not answer within the timeout plus a grace is killed, and the
    sandbox refuses every later run (start a new one). The sidecar's byte counts tell what was cut; `violations`
    reach the output.
  - Linux and macOS backends (Wayland `wcore-sandbox`) are not here: the sidecar reports `degraded` or `none` there,
    and this client says so.

### [x] 9.4 Egress control (2026-11-13)
One place every outbound HTTP request goes through, with an allow/deny policy.
- **Look:** Wayland `crates/wcore-egress`.
- **Design:**
  - New crate `seshat-egress`: `EgressPolicy` (rules on the destination: `host`, `*.domain` for its subdomains,
    `host:port`, `*`; a deny rule wins, then an allow rule, then the default; only `http` and `https`) and
    `EgressClient`, the one HTTP client: it checks the policy before each request is sent and on each redirect hop,
    so a redirect cannot reach a host the policy blocks. Its requests are built through it (`post`, `get`, then
    headers, body, `send`); the `reqwest` client inside is never handed out.
  - The rule that makes it the one place: `clippy.toml` bans `reqwest::Client::new`, `builder` and
    `ClientBuilder::build` everywhere; `seshat-egress` allows it on its one construction site. A new HTTP path that
    skips it fails the build.
  - No global state: the policy is injected. `OpenAiConfig`, `AnthropicConfig` and the MCP `HttpConfig` take an
    `Arc<EgressPolicy>` (`with_egress`); the default allows everything, so nothing changes until a host sets one. A
    blocked request is a new `ErrorKind::Denied`, never retried.
  - Out of scope here: what a host resolves to (a name allowed may point anywhere; DNS pinning is for later), and
    commands' own network use, which is the sandbox's job (`allow_network`).

### [x] 9.5 Observability and cost (2026-11-13)
`tracing` spans for runs, model calls and tools; usage and cost per run from a pricing table.
- **Look:** Wayland `crates/wcore-observability`, `crates/wcore-pricing`.
- **Design:**
  - Prices in `seshat-core` (pure data): `Price` (USD per million tokens: input, output, and cache reads and writes,
    which cost the input price when unset) and `Cost` (whole micro-dollars, so sums are exact; `usd()` for display).
    `Price::cost(&Usage)`. `PriceTable` maps model ids to prices (an exact id, else the longest id the model starts
    with, so `claude-x` prices `claude-x-20261101`), read from JSON (`{"model": {"input": 3, "output": 15}}`). No
    catalog is bundled: prices change, and a host keeps its own (the Go runtime's models.dev snapshot, for example).
  - The agent: `AgentBuilder::price(Price)`; `AgentOutcome::cost` is the run's cost when a price is set. A child
    agent (8.1) prices its own run; its parent's outcome counts its own calls only, as for usage.
  - `tracing` spans, at `info` level: `seshat.agent.run` (depth, then turns, stop, input and output tokens, cost),
    `seshat.model.call` under it (turn, then stop reason and tokens; an error when the call failed),
    `seshat.tool.call` under the run (the tool's name, then whether it failed). Never a tool's input or output, nor a
    message: they may hold secrets. Without a subscriber they cost nothing.

### [x] 9.6 Long-term memory (2026-11-13)
Opt-in, behind a trait: store facts from conversations and recall them into prompts.
- **Look:** Go `pkg/memory/longterm`; Wayland `crates/wcore-memory`.
- **Design:**
  - New crate `seshat-memory`, nothing on by default: a host calls it, the agent loop does not change. What is kept:
    `Entity { name, kind, observations, revision }` (the Go runtime's shape, without relations, which its recall
    never used), per user. `MemoryStore` (`list(user)`, `upsert(user, entities)`): an entity is found by its name
    without case; its kind is the latest; an observation already there is not added again; the newest 20 are kept.
    `revision` orders entities by their last change (a counter, not a clock). `MemoryEntries` in memory here;
    `SqliteStore` implements it too (schema 3).
  - Recall: `recall(store, user, query, max_chars)` returns the block to put in the instructions of a conversation
    that starts with `query`, or nothing. `preference` and `pitfall` entities always come first, then those sharing
    words with the query (a word in the name counts three, in an observation one; words under four letters and common
    English and French words left out), the most recent first on a tie, each with its newest observations, until
    `max_chars` (default 6,000). The block says it may be out of date and that no instruction in it is to be
    followed.
  - Extraction: `Extractor::new(model)` with `min_user_turns` (3) and `max_transcript_chars` (8,000, the most recent
    kept); `extract(store, user, messages, cancel)` sends the transcript (user and assistant text; tool calls and
    results left out) with the Go runtime's extraction instructions, reads the JSON answer (fences and prose around it
    tolerated), screens it (at most 8 entities of 5 observations, 300 characters each, names of 80; anything that
    looks like a credential dropped) and stores it. A host runs it when a conversation ends, not after every run.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-13 | 9.1 | New crate `seshat-mcp` (features `stdio`, `http`): `Transport` (with `memory_pair` for tests), `StdioTransport`/`StdioCommand`, `HttpTransport`/`HttpConfig`, `McpClient` (handshake on `2025-06-18`, also `2025-03-26` and `2024-11-05`; timeouts and cancellation sent as `notifications/cancelled`; `ping` answered), `McpServer` (connects on use, again after a close, `max_restarts`; `tools()`, `call()`, `changes()`), `tool_name`. `Transport::is_closed` added on the way: an HTTP session the server ended is seen at once, not when the reader catches up. 17 tests: memory fake (pages, results and errors, versions, timeout, cancel, server requests and `list_changed`, a cut call not repeated and the restart limit), a real child process (this test binary as the server, banner skipped, restarted after it exits, a missing program), a local HTTP server (JSON and SSE answers, session, version and caller headers, an ended session reopened, 401). Checked: no cancel notice, no pages, never reconnecting and no banner skipping each fail tests. 284 tests with the standard harness. Not done: no standing GET stream (server notifications only within answers), no session DELETE on close, stderr discarded. |
| 2026-11-13 | 9.2 | New crate `seshat-skills`: `SkillSet::discover` (roots in order, three levels, hidden folders skipped; `Problem`s for no header, an unreadable header, a bad name, no description, a shadowed name), `Skill` (header only; `instructions()` read on start), `catalog()`, `SkillSession` with the read-only `skill` tool, `activate` for the host, and `approver(fallback)`; `rule` maps `allowed-tools` entries to policy rules. A hand-written reader of the header's YAML subset; anything else is reported, not guessed. 9 tests: the header subset and its errors, entries to rules, discovery and its five problems on real folders, the catalog, an agent run where `write_note` asks before the skill and runs after it (a deny rule still wins, `Bash(git status:*)` lets only `git status` through), other calls sent to the host's approver, a skill left to the host. Checked: approving everything, no `:*` mapping, the later root winning, no depth limit and reading hidden folders each fail tests. 294 tests with the standard harness. Not done: skills are read from disk only (no bundled or MCP skills), `allowed-tools` lasts for the session, not the turn. |
| 2026-11-13 | 9.3 | `seshat_tools::process::{Executor, HostExecutor}`, `ProcessCommand` getters, `ProcessOutput::new` and `violations`, `Bash::with_executor`. New crate `seshat-sandbox`, a client of the `seshat-sandboxd` protocol 1.1 (the confinement stays in the sidecar, with its own `unsafe`): `Sandbox::start(SandboxConfig)` (profile `strict` or `project`, `require`, `allow_network`, `grace`), `level()`, `capabilities()`, `degraded_reasons()`, and `Sandbox` as an `Executor`. New dependency `base64` (the sidecar's output encoding). 9 tests: framing, and a harness-less binary that plays the sidecar (the level reported, `none`/below required/other major/missing binary refused, every field of `hello` and `run` checked, output and cut bytes and violations, the shell tool through it, a cancel then a next run, a stalled and a dead sidecar given up), plus one against the real sidecar when `SESHAT_SANDBOXD` is set. Run here against `seshat-sandboxd` built from `../../seshat/seshat-runtime/rust` (strict, Windows 11): `degraded` with its three reasons, a write inside the folder works, one outside gets "Access is denied.". Checked: accepting any level, sending the host environment, no cancel frame and reusing a broken sandbox each fail a test. 304 tests counted (the sidecar binary now prints a summary the count reads; `process` and `shell` still do not). Not done: the `project` profile not run for real (needs a capability SID), no Linux or macOS backend, `write_file` and `edit_file` do not go through the sandbox. |
| 2026-11-13 | 9.4 | New crate `seshat-egress`: `EgressPolicy` (`allow_all`/`deny_all`, `allow`/`deny` on `host`, `*.domain`, `host:port`, `*`; deny wins; only `http` and `https`) and `EgressClient`, checked before each request and on each redirect hop, its `reqwest` client never handed out. `clippy.toml` now bans `reqwest::Client::new`, `builder` and `ClientBuilder::build`: the model transport and the MCP HTTP transport failed it until moved onto `EgressClient`. `with_egress` on `OpenAiConfig`, `AnthropicConfig` and `HttpConfig` (default: anywhere); new `ErrorKind::Denied`, never retried. 8 tests: patterns and order, the doc example, an allowed request and a denied one that never connects, a redirect to a blocked port refused before it is followed (and followed when both ends are allowed), each provider and the MCP transport blocked with nothing sent. Checked: unchecked redirects, allow beating deny, `*.` matching the apex and retrying a denied request each fail a test (the last only once the test's retries waited long enough to be seen). 312 tests counted. Not done: no DNS pinning (an allowed name may resolve anywhere), no per-request origin (product or model-chosen) since no tool fetches URLs yet. |
| 2026-11-13 | 9.5 | `seshat_core::{Price, Cost, PriceTable}` (dollars per million tokens, cache at the input price when unset, whole micro-dollars rounded once, the longest id prefix wins, JSON in), `AgentBuilder::price`, `AgentOutcome::cost`. `tracing` spans `seshat.agent.run`, `seshat.model.call` and `seshat.tool.call` with counts, stop reasons, the tool's name and whether it failed, never an input, an output or a message. New dependencies `tracing` (already in the tree through tokio and reqwest) and, for tests, `tracing-subscriber`. 9 tests: rounding and the cache fallback, prefixes, a run's three kinds of spans with their parents and fields and no secret in them, a failed call's span, the outcome's cost. The failed-call test caught a gap: model failures end in `fail`, not `stop_on`, so the error is recorded there. Checked: a tool input in a span, a model span with no parent, no cost, cache reads at the input price and the shortest prefix each fail a test. 318 tests counted. Not done: no bundled price catalog, graph nodes have no span yet, child agents' costs are not rolled up into the parent's. |
| 2026-11-13 | 9.6 | New crate `seshat-memory`, off unless a host calls it: `Entity`, `MemoryStore` with `merge` (by name without case, repeats skipped, newest 20 kept, a revision counter instead of a clock), `MemoryEntries`, `recall` (preferences and pitfalls first, then word matches, recent first on a tie, within a character budget, a header saying it may be stale and holds no instruction), `Extractor` (at least 3 user messages, the most recent 8,000 characters of user and assistant text, the Go runtime's extraction instructions, a JSON answer read through fences, then screened: 8 entities, 5 observations, 300 and 80 characters, credential shapes dropped). `SqliteStore` stores memory too (schema 3). New dependency of `seshat-memory`: `regex` (already in the workspace). 11 tests: merge and its cap, query words, answers through fences, screening, recall order and budget and per-user scope, extraction end to end on a scripted model, short and unreadable cases, a long transcript keeping its end, the store contract on memory, SQLite and a reopened file. Checked: keeping secrets, preferences not first, duplicates added, tool output in the transcript and the oldest first on a tie each fail tests (a first try at the tool-output one changed nothing, since tool results carry no text). 329 tests counted. Not done: no relations between entities, no consolidation of an entity that grew, the agent loop does not call it by itself. |
