## Phase 10 — Hosts (only when phases 1 to 8 are done)

Decided in [ADR 0002](../decisions/0002-first-host-is-a-cli.md): the first host is a command-line agent, `seshat-cli`
(binary `seshat-rs`). A server for SeshatOS and bindings need their own ADR later.

### [x] 10.1 One-shot runs (2026-11-13)
`seshat-rs "prompt"`: the provider and model from flags or the `SESHAT_*` variables of `examples/agent.rs`, the file,
search and shell tools in the current directory, the answer and the tool calls streamed, approvals asked in the
terminal, Ctrl-C cancels, an exit code that says how the run stopped.
- **Exit:** offline tests with the scripted provider (a run, a denied write, a cancel); the owner runs it against a
  real provider, which also ticks 4.4.
- **Design:**
  - Crate `seshat-cli`, binary `seshat-rs`. `main.rs` only reads the process (arguments, variables, the terminal,
    Ctrl-C) and builds the model; `lib.rs` holds the rest, so tests drive it with a scripted model and in-memory
    input and output.
  - `seshat-rs [options] <prompt>`; options: `--provider openai|anthropic|scripted` (`SESHAT_PROVIDER`),
    `--base-url` (`SESHAT_BASE_URL`; default the provider's public API), `--model` (`SESHAT_MODEL`), `--dir`
    (`SESHAT_WORKDIR`, default `.`), `--auto` (`SESHAT_AUTO=1`: changes run without asking), `--max-turns` (30),
    `--help`, `--version`. The key only from `SESHAT_API_KEY`, never a flag (it would show in the process list and
    the shell history). Parsed by hand: a few flags do not need a dependency. `scripted` answers without a network,
    a smoke test of the whole path.
  - Tools: the file tools, `grep`, and the shell of `Shell::detect`, in the directory. The default policy: reading
    runs, changes are asked. On a terminal the question is asked on stderr and read from stdin (`o` once, `t` for the
    rest of the run, anything else refuses); without a terminal there is no one to ask, so changes are denied unless
    `--auto`.
  - Output: the answer's text on stdout as it streams; tool calls (input cut to 200 characters), results (first
    line), denials and a closing line (stop, model calls, tokens, time) on stderr, so `seshat-rs "..." > answer.txt`
    keeps only the answer.
  - Exit codes: 0 finished, 1 failed, 2 bad usage, 3 a limit was reached (turns, tokens, time, output), 4 the model
    refused, 130 cancelled (Ctrl-C).

### [x] 10.2 Sign in with a ChatGPT account (2026-11-13)
Use a ChatGPT subscription instead of an API key: a provider for the Codex backend (`chatgpt.com/backend-api/codex`,
the Responses API, not Chat Completions) in `seshat-model` behind its own feature; the device-code sign-in of
`auth.openai.com` and token refresh in the library, the tokens kept by the host through an injected store;
`seshat-rs login` and `logout` in the CLI.
- **Look:** Go `internal/auth/oauth`, `internal/providers/client_codex.go` (what was learned live: `store` must be
  false); `../../references/agents-cli/codex/codex-rs/login` (Apache-2.0) for edge cases of the device flow and refresh.
- **Note:** the sign-in uses the OAuth client of OpenAI's own Codex product, not a public API: it may change or be
  blocked without notice. The Go runtime already takes the same risk.
- **Exit:** offline tests against a local fake of the auth and Codex endpoints (sign-in, an expired token refreshed,
  a refused refresh asking to sign in again, a streamed answer with a tool call); the owner signs in for real.
- **Design:**
  - In `seshat-model`, feature `codex`, module `codex`:
    - `CodexModel` (`CodexConfig { base_url, model, credentials, retry, timeouts, egress }`, base URL
      `https://chatgpt.com/backend-api/codex`): a POST to `/responses` with `{model, instructions, input, tools,
      stream: true, store: false}`. The input items: user text (`input_text`), assistant text (`output_text`), tool
      calls (`function_call` with `call_id`, `name`, `arguments` as a JSON string) and results (`function_call_output`).
      Events read: `response.output_text.delta`, `response.output_item.done` (a `function_call`),
      `response.completed` (usage, cached tokens), `response.failed`. It sends `originator: codex_cli_rs`, which the
      backend expects (the Go runtime learned it live), but its own `User-Agent`: it does not pretend to be Codex
      beyond what is required.
    - The token is asked for each call from a `TokenSource` (`token()`), so a refreshed one is used at once: the
      shared HTTP transport takes the `Authorization` header per call. A 401 is `ErrorKind::Auth`, with a message
      that says to sign in again.
  - `codex::auth`: the sign-in of `auth.openai.com` with the client id of OpenAI's Codex (`ChatGptAuth`):
    `start()` asks for a device code (`/api/accounts/deviceauth/usercode`), the person types the code at
    `<issuer>/codex/device`, `finish()` polls `/api/accounts/deviceauth/token` (403 and 404 mean "not yet"), then
    trades the authorization code and its PKCE verifier at `/oauth/token` (retried on `token_exchange_user_error`),
    and `refresh()`. `Tokens { access, refresh, id, expires_at }` (seconds since 1970; the clock is injected, the
    system clock by default). `TokenStore` (`load`, `save`, `clear`), `MemoryTokenStore` for tests.
    `ChatGptSession` is the `TokenSource`: it loads, refreshes when under 5 minutes are left (and saves), and says to
    sign in when there is nothing or the refresh is refused. Tokens and codes are never logged nor put in an error.
  - The CLI: `seshat-rs login` (prints the address and the code on stderr, waits, saves), `seshat-rs logout`, and
    `--provider chatgpt` (a model is still required). Tokens live in `<home>/.seshat-rs/chatgpt.json` (`SESHAT_HOME`
    overrides `<home>`), written with owner-only permissions on Unix. `SESHAT_CHATGPT_ISSUER` and the base URL can
    point at a test server.

### [x] 10.3 Conversations (2026-11-13)
An interactive loop on one session, kept in the SQLite store; `--resume` takes a session back; context compaction on.
- **Exit:** tests: a conversation survives a restart; a long one stays within its budget.
- **Design:**
  - `seshat-rs chat` starts a conversation, `seshat-rs chat --resume <id>` (or `last`, the latest created) goes on
    with one; `--resume` without `chat` is a usage error. The other options are those of one-shot runs, plus
    `--context <tokens>` (default 100,000): the budget of the context policy, on for every chat, the summaries made by
    the same model.
  - Sessions live in `<home>/.seshat-rs/sessions.db` (the `SqliteStore` of 6.2), with the directory, provider and
    model as metadata. Each line typed is one run of `Agent::stream_in`, which writes as it goes, so a conversation
    cut by a crash keeps what was said. The session id is printed on stderr when the chat starts, to resume it.
  - The loop reads a line after `> ` on stderr: an empty line is skipped, `/exit` or the end of input ends the chat.
    One reader serves both the lines and the approvals, so a question asked during a turn reads the next line. On a
    terminal Ctrl-C stops the answer in progress, not the chat (a fresh cancel token per turn); without a terminal the
    lines can be piped in, and changes are denied as in one-shot runs.
  - The code: `chat.rs` holds the loop and `Interrupt` (the per-turn token Ctrl-C fires); the agent building and the
    event printing of one-shot runs are shared, not copied.

### [x] 10.4 Capabilities from a configuration file (2026-11-13)
One file for the providers, the permission policy, MCP servers, skill folders, the sandbox and the egress policy.
- **Exit:** tests with a file holding each section; a broken file is reported with where it is wrong.
- **Design:**
  - One TOML file, `<home>/.seshat-rs/config.toml`, or the one `--config <path>` (`SESHAT_CONFIG`) names; a missing
    default file is no configuration, a missing named one is an error. New dependency `toml` (1.1, parsing and serde
    only): it reports where a file is wrong (line and column), which a hand parser would do worse. Unknown keys are
    errors, so a typo is not silently ignored.
  - Sections: top-level `provider`, `model`, `base_url`, `api_key_env` (the name of the variable holding the key: the
    key itself never goes in the file), `max_turns`, `context`; `[permissions]` (`mode` = `ask`, `read-only` or
    `auto`, then `allow`, `ask`, `deny` rules); `[[mcp]]` (a `name`, then `command` with `args` and `env`, or `url`
    with `headers`, and `timeout_secs`); `[skills]` (`folders`); `[sandbox]` (`program`, `profile`, `capability_sid`,
    `deny_read`, `require`, `allow_network`); `[egress]` (`default` = `allow` or `deny`, `allow`, `deny`).
  - Precedence: a flag, then a `SESHAT_*` variable, then the file, then the defaults. `--auto` still means everything
    runs; without it the file's `[permissions]` (or the default policy) applies.
  - What it turns on: the egress policy for every provider, the sign-in and the MCP HTTP servers; the MCP servers'
    tools, added to the registry (a server that does not start is reported and left out, the run goes on); the
    skills, their catalog in the instructions, the `skill` tool and the skill approver in front of the terminal's;
    the sandbox as the shell's executor (one that does not start stops the run: never a silent host fallback).
  - The code: `config.rs` reads and checks the file; `prepare` builds what a run or a chat uses (tools, instructions,
    approver, egress) from the options, so both use the same path.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-13 | 10.1 (offline part) | New crate `seshat-cli`, binary `seshat-rs`: `parse` (flags over `SESHAT_*` variables, the key from `SESHAT_API_KEY` only, `--api-key` refused), `tools` (files, `grep`, the detected shell), `run` (the answer on stdout, tools, denials and a closing line on stderr, changes asked on the terminal or denied without one, `--auto`), `Exit` codes 0/1/2/3/4/130; `main.rs` only reads the process. No new dependency (flags parsed by hand). 8 tests: flags and variables, bad command lines, stdout against stderr, a denied change, an asked change refused then approved, `--auto`, Ctrl-C and a limit, the binary itself on the scripted provider and on bad usage. Checked: cancel exiting 1, always auto, any answer approving, the answer on stderr and a key flag accepted each fail tests. 337 tests counted. Not ticked: waits for the owner to run it against a real provider (which ticks 4.4 too). |
| 2026-11-13 | 10.2 (offline part) | `seshat-model` feature `codex`: `codex::{CodexConfig, CodexModel, TokenSource, StaticToken, CODEX_BASE_URL}` (Responses API body with `store: false`, the stream events read, `originator: codex_cli_rs` but our own `User-Agent`, the token asked per call through a per-call header on the shared transport) and `codex::auth::{ChatGptAuth, DeviceCode, Tokens, TokenStore, MemoryTokenStore, ChatGptSession}` (device code, polling where 403 and 404 mean "not yet", the code traded with its PKCE verifier and retried on `token_exchange_user_error`, refresh under 5 minutes left keeping the old refresh token when none comes back, one refresh at a time, an injected clock). The CLI: `login`, `logout` (`-- login` stays a prompt), `--provider chatgpt`, `FileTokenStore` (written beside then moved over, owner-only on Unix). No new dependency. 18 tests: the input items, the stream decoded and its failures, the form encoding and tokens kept out of `Debug`, a streamed answer with a tool call and its headers, a 401, the whole device sign-in, a refresh used at once and kept, no tokens and a refused refresh, then in the CLI the options, the token file, a login showing the code and keeping the tokens, a refused one. Checked: `store: true`, never refreshing, 403 not taken as pending, the refresh token dropped and `-- login` taken as the command each fail tests. 351 tests counted. Not ticked: waits for the owner to sign in for real. Not done: no `chatgpt-account-id` header (the Go runtime works without it), no retry after a 401 with a fresh token. |
| 2026-11-13 | 10.3 | `seshat-rs chat`, `--resume <id>` (or `last`), `--context <tokens>`; `chat.rs` holds the loop and `Interrupt` (a fresh cancel token per turn, so Ctrl-C stops an answer, not the chat); the agent building and event printing of one-shot runs are now shared (`build_agent`, `show`); sessions in `<home>/.seshat-rs/sessions.db` through `SqliteStore`, one `stream_in` per line; the lines and the approvals read from one input. Also fixed on the way: the 10.2 `main.rs` had real line breaks inside two string literals, written by a script, where `\n` was meant. No new dependency (`seshat-store` was already ours). 6 tests: the options, turns that see the ones before (empty lines skipped, `/exit` ends), a conversation resumed after a restart by id and by `last`, an unknown id, a long one where every request stays within a 3,000-token budget, Ctrl-C stopping one answer while the next runs, an approval read from the next line. Checked: compaction off, the same token every turn, `last` meaning the first and approvals read elsewhere each fail a test (the `last` one only once a second conversation was added to the test). 357 tests counted. |
| 2026-11-13 | 10.4 | `seshat-cli`: `config::Config` read from `<home>/.seshat-rs/config.toml` or `--config` (`SESHAT_CONFIG`), unknown keys refused, errors as `path: line L, column C: ...`, then checks the parser cannot make (an MCP server with both a command and a URL or neither, a name twice, `project` without a SID); top-level settings, `api_key_env` (the key stays out of the file), `[permissions]`, `[[mcp]]`, `[skills]`, `[sandbox]`, `[egress]`; flags, then variables, then the file. `prepare` builds the tools (the sandbox as the shell's executor, MCP tools added, the `skill` tool), the instructions with the skills' catalog, the skill approver in front of the terminal's; `egress` gives the policy to every provider, the sign-in and MCP over HTTP; `policy` is `--auto`, else the file's, else the default. New dependency `toml` 1.1 (parsing and serde only), for errors with their line and column. 8 tests: every section read, broken files with their place, the precedence, a named file that must exist, the file's permissions and `--auto`, skills offered and a broken MCP server left out, a sandbox that does not start stopping the run, the file's egress and deny rule reaching a run. Checked: unknown keys ignored, the file beating a flag, `--auto` ignored, a sandbox failure falling back to the host and the egress deny rules dropped each fail a test (the last two only once rewritten: the first tries did not compile or edited the wrong file). 365 tests counted. Not done: no MCP server started for real from a file in the tests (the MCP crate tests that), the sandbox and MCP servers are started again for each chat or run. |
| 2026-11-13 | 10.1 (real run) | `seshat-rs` against z.ai (`SESHAT_PROVIDER=openai`, `https://api.z.ai/api/paas/v4`, `glm-5.3`): asked what `seshat-agent` does, it listed and read four files and answered correctly in French: 4 model calls, 6,913 tokens in, 407 out, 17.4 s, exit 0. The Go runtime sends the z.ai key as `x-api-key`; `Bearer` works too, so no provider change was needed. The key came from `private/.env.dev` without being printed. |
| 2026-11-13 | 10.2 (real run) | `seshat-rs login` against the real `auth.openai.com`: the address and code were shown, the owner typed the code in a browser, the sign-in finished by itself and saved `~/.seshat-rs/chatgpt.json`. Then `--provider chatgpt --model gpt-5.6-sol`, asked what `seshat-memory` does: it listed, globbed and read five files in one batch and answered correctly in French, 3 model calls, 12,711 tokens in, 329 out, 11.0 s, exit 0. The refresh was not exercised (a fresh token); it is covered offline. |
