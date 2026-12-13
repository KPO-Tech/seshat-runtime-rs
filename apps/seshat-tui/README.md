# seshat-tui

The terminal client of Seshat: a conversation with the agent, streamed in your terminal. It calls
[`seshat-host`](../../crates/seshat-host) in process, so it needs no server and no port
([ADR 0017](../../docs/decisions/0017-terminal-client-in-place-of-the-gpui-one.md)).

**Status: in progress** ([phase 19](../../docs/roadmap/README.md)). It cannot ask for your approval or put the agent's
questions to you yet: a change that would need your approval is refused.

## Run

From the repository root, with a local [Ollama](https://ollama.com):

```sh
make run ARGS="tui --provider ollama --model qwen3:8b"
```

A hosted provider takes `--provider`, `--base-url`, `--model` and its key in `SESHAT_API_KEY`; `seshat-rs --help` lists
the options.

## Keys

| Key | What it does |
|---|---|
| `Enter` | Send the message |
| `Alt+Enter`, `Ctrl+J` | New line (`Shift+Enter` too, where the terminal reports it) |
| `Ctrl+P` | Open or close the panel; `Esc` goes back in it |
| `Esc` | Stop the answer being written, or clear the input |
| `Ctrl+C` | Stop the answer; again, or when idle, leave |
| `Ctrl+D` | Leave, when the input is empty |

## Code

[`state`](src/state.rs) holds what the screen shows and knows nothing of a terminal, [`view`](src/view) draws it with
`ratatui`, and [`app`](src/app.rs) owns the terminal, the keys and the bridge to the host.
