## Phase 3 — Tools (`seshat-tools`)

### [x] 3.1 Tool trait, typed arguments, registry (2026-11-12)
`trait Tool` (spec, call with context and cancellation), a typed helper where arguments are a Rust struct with a
generated JSON schema, `ToolOutput` (text, structured, error), `ToolRegistry`.
- **Exit:** tests: invalid arguments become a tool error the model can read, not a crash.
- **Design:**
  - New crate `seshat-tools`, depending on `seshat-core`.
  - `trait Tool: Send + Sync { fn spec(&self) -> &ToolSpec; fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext)
    -> ToolFuture<'a>; }` with `ToolFuture<'a> = Pin<Box<dyn Future<Output = ToolOutput> + Send + 'a>>`: object-safe, so
    the registry holds `Arc<dyn Tool>`, with no `async-trait`. A call never returns an error type: every failure is a
    `ToolOutput` the model reads.
  - `ToolOutput { content: Vec<ToolResultContent>, structured: Option<Value>, is_error }` (`#[non_exhaustive]`), built
    with `text`, `error`, `json` (the value as text for the model, kept as `structured` for programs) and `with_image`;
    `into_block(id)` makes the `ContentBlock::ToolResult` of step 1.1.
  - `ToolContext { working_dir, cancel }` (`#[non_exhaustive]`, `ToolContext::new`): what every call gets. Later steps
    add to it (permissions, the process helper) without breaking tools.
  - Typed tools: `trait TypedTool: Send + Sync + 'static { type Args: DeserializeOwned + JsonSchema; fn name(&self);
    fn description(&self); fn run(&self, args, ctx) -> impl Future<Output = ToolOutput> + Send; }`, so an implementation
    writes a plain `async fn run`. `Typed::new(tool)` turns it into a `Tool`: the spec is generated once from `Args`
    with `schemars`, cleaned for providers (no `$schema` or `title`, `properties` always present), and arguments are
    decoded with serde. Bad arguments become `invalid arguments for `name`: <serde's message>`.
  - `ToolRegistry`: `register` (`Arc<dyn Tool>`) and `register_typed`, refusing a duplicate name, a name providers
    reject (`^[a-zA-Z0-9_-]{1,64}$`) or a schema that is not an object schema, with an `InvalidInput` error; `specs()`
    (in registration order), `get`, `names`. `call(name, input, ctx)` always gives a `ToolOutput`: an unknown name lists
    the known ones; arguments that are a JSON string (what the providers keep when the model's JSON does not parse) are
    reported as unparseable; a panicking tool becomes an error output; cancellation ends the call at once (the tool's
    future is dropped) with an error output.
  - New dependencies: `schemars` 1 (JSON schema from Rust types; writing it would be a project of its own), `serde`,
    `serde_json`, `futures-util` with `std` (catching a tool's panic), `tokio` (`macros`, to race cancellation),
    `tokio-util` (`CancellationToken`).

### [x] 3.2 Process helper (2026-11-12)
One place to run commands: argv only, working directory, environment allow-list, timeout, output cap with truncation
announced, kill of the whole process tree on cancel (job object on Windows, process group on Unix).
- **Look:** Go `internal/tools/bash`, `../../seshat/seshat-runtime/rust/sandboxd/src/exec.rs`.
- **Exit:** tests for timeout, cancel killing a child of a child, output truncation, non-zero exit.
- **Design:**
  - Module `seshat_tools::process` behind the feature `process` (off by default; `shell` will need it).
  - `ProcessCommand::new(program, working_dir)` with `arg`/`args`, `env` (a variable set for the command),
    `inherit_env` (replace the allow-list), `stdin` (bytes written then closed), `timeout` (default 2 min) and
    `output_limit` (bytes kept per stream, default 64 KiB). The environment starts empty: only the allow-listed
    variables of the host pass (`PATH`, `HOME`, `LANG`, `TMPDIR`, and on Windows `SYSTEMROOT`, `COMSPEC`, `PATHEXT`,
    `USERPROFILE`, `TEMP`...; names compared without case on Windows), so keys in the host's environment do not leak to
    model-driven commands. Arguments are argv entries, never a shell string.
  - `run(&command, &cancel) -> Result<ProcessOutput>`. `ProcessOutput { outcome, stdout, stderr }`, `outcome` is
    `Exited { code: Option<i32> }` (no code when a signal ended it) or `TimedOut`; a non-zero exit is an outcome, not an
    error. Errors: the program could not start (`ErrorKind::Tool`), or `cancel` fired (`Error::cancelled()`), in which
    case the tree is killed first.
  - The whole tree: on Windows a job object (the process starts suspended, joins the job, then resumes, so no
    grandchild escapes), with `CREATE_NO_WINDOW` so a GUI host shows no console; on Unix a process group. On timeout,
    on cancel, and also when the command exits normally, whatever it left running in its tree is killed, so no stray
    process outlives a call (a background server is the shell tool's business, step 3.4).
  - Output: each stream keeps its first and last halves of `output_limit`; what is dropped in between is replaced by
    `[... N bytes omitted ...]`, so the model knows. Bytes are decoded as UTF-8, invalid sequences replaced. After the
    process ends, the pipes are read for at most 2 s more (a process outside the tree may hold them open).
  - New dependencies (optional, feature `process`): `process-wrap` 10 (Apache-2.0 or MIT, from watchexec), because a
    job object or a process group needs `unsafe` system calls and this workspace forbids `unsafe` code; `windows` 0.62
    on Windows only, for the `CREATE_NO_WINDOW` value (already a dependency of `process-wrap`); `tokio` `process`.
  - Tests: an integration test without the default harness (`harness = false`) re-runs its own binary as the child
    process, so the child-of-a-child, output and exit cases are the same Rust code on Windows, Linux and macOS, with no
    shell or system tool involved.

### [x] 3.3 Built-in file tools (feature `fs`) (2026-11-12)
`read_file` (ranges, binary detection), `write_file`, `edit_file` (exact replace, unique match), `list_dir`, `glob`.
All confined to the context's working directory.
- **Look:** Go `internal/tools/files`; Wayland `crates/wcore-tools/src`.
- **Exit:** tests in temp dirs, including path escapes (`..`, symlinks) refused.
- **Design:**
  - Module `seshat_tools::fs` behind the feature `fs`: five `TypedTool`s, `ReadFile`, `WriteFile`, `EditFile`,
    `ListDir`, `Glob` (each `Default`, limits as public fields), and `fs::register_all(&mut registry)`.
  - Confinement (`fs::resolve`): a path is relative to `ctx.working_dir` (an absolute path is accepted only inside it);
    `.` and `..` are resolved lexically and the result must stay under the root; then the deepest existing part of
    the path is canonicalized (symlinks followed) and must still be under the canonical root, so a link that points
    outside is refused, for reading and for writing a new file below it. Paths shown to the model are relative to
    the root with `/`. This is a guard against mistakes, not a sandbox: a file swapped for a link between the check
    and the use is the sandbox's business (phase 9).
  - `read_file { path, offset?, limit? }`: numbered lines (`cat -n` style), from line `offset` (1-based), at most
    `limit` lines (default and cap 2000), each line cut at 2000 characters with a marker; a footer says which lines
    were shown out of how many and how to read on. Refused: directories, files over 10 MiB, binary files (a NUL byte
    in the first 8 KiB). Invalid UTF-8 elsewhere is replaced, not refused.
  - `write_file { path, content }`: creates missing parent directories, replaces an existing file, says which.
  - `edit_file { path, old_string, new_string, replace_all? }`: exact text replacement. `old_string` must occur once
    unless `replace_all`; zero or several matches are an error that says how many and what to do. If the file uses
    CRLF and `old_string` has bare LF, both strings are matched in CRLF form. The Go rule "read before edit" needs
    session state and comes with phase 6.
  - `list_dir { path? }`: sorted entries, `/` after directories, `@` after links, at most 1000 with a note.
  - `glob { pattern, path? }`: a glob such as `**/*.rs` matched against paths relative to `path` (default the root),
    walking with `.gitignore` rules and without following links; newest first, at most 100 with a note.
  - The file work of each call runs in one `spawn_blocking` task (std's file API is blocking anyway); the walk checks
    cancellation as it goes.
  - New dependencies (optional, feature `fs`): `ignore` 0.4 (ripgrep's walker with `.gitignore` rules; 3.4's `grep`
    uses it too) and `globset` 0.4 (glob matching where `*` stops at `/`; already a dependency of `ignore`), `tokio`
    `rt`. Dev: `tempfile` 3.

### [x] 3.4 Shell and search tools (features `shell`, `search`) (2026-11-12)
`bash` on the process helper; `grep` (regex, globs, result cap).
- **Exit:** tests; `bash` never builds a command string from model input beyond the single script it is given.
- **Design:**
  - Shared code: the path confinement (`resolve`) and the directory walk of 3.3 move to private modules built with
    either `fs` or `search`; `fs::resolve` stays where it is for users.
  - `seshat_tools::shell` (feature `shell`, needs `process`): `Shell { program, args, kind }` says how a script is run:
    the script is the one argv entry after `args` (`bash -c <script>`, `powershell -NoProfile -NonInteractive -Command
    <script>`), nothing else of the model's input reaches the command line. `Shell::detect()`: on Unix `bash`, else
    `sh`; on Windows a `bash.exe` on `PATH` that is not the WSL launcher (System32, WindowsApps), else Git Bash at
    `%ProgramFiles%\Git\bin\bash.exe`, else `pwsh`, else Windows PowerShell. The caller may give its own `Shell`.
  - The `Bash` tool `{ command, timeout_secs? }` runs on the process helper in `ctx.working_dir`, with its default
    environment allow-list. Its name is `bash` for a POSIX shell and `powershell` for PowerShell, and its description
    names the shell, so the model writes the right language. A requested timeout is capped (`max_timeout`, 10 min;
    default 2 min). The output gives the exit code (or the timeout), then stdout, then stderr under `[stderr]`, each
    already capped by the helper.
  - `seshat_tools::search` (feature `search`): the `Grep` tool `{ pattern, path?, glob?, case_insensitive? }`: a
    `regex` (linear time on any input, so a model's pattern cannot hang the search) over the files under `path` (or
    one file), filtered by `glob`, with the walk of `glob` (gitignore rules, `.git` skipped, links not followed),
    sorted by path. Lines come as `path:line: text`, each cut at 300 characters, at most 100 matches with a note.
    Binary files (a NUL in the first 8 KiB) and files over 10 MiB are skipped. Cancellation is checked per file.
  - New dependency (optional, feature `search`): `regex` 1 (the regex engines are already in the tree through
    `ignore`).
  - Tests: the argv guarantee runs the tool with a `Shell` whose program is the test binary itself, which reports
    the arguments it got: a script full of quotes, `;`, `&&`, `$( )` and backticks must arrive as one unchanged
    argument. Real-shell tests (output, exit code, stderr, timeout, working directory) use the detected shell.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 3.4 | `seshat_tools::shell` (`Shell`, `ShellKind`, `Bash`) and `seshat_tools::search` (`Grep`); confinement and the walk moved to the public `seshat_tools::paths` module, built with `fs` or `search` (so `fs::resolve` is now `paths::resolve`). On this machine `PATH` holds only the WSL launcher (`WindowsApps\bash.exe`), so detection skips it and falls back to Git Bash. The argv test runs the tool with this test binary as the shell: a script with quotes, `;`, `&&`, `$( )` and backticks arrives as one unchanged argument, and splitting the script makes it fail. Real-shell tests ran with Git Bash and with Windows PowerShell; `sh`/`bash` on Linux and macOS only in CI. 4 grep tests. 127 tests with the standard harness plus 9 process and 10 shell tests. Phase 3 complete. |
| 2026-11-12 | 3.3 | `seshat_tools::fs` (feature `fs`): `read_file`, `write_file`, `edit_file`, `list_dir`, `glob`, `register_all`, and `resolve` for confinement. 10 tests through the registry in temp dirs and one unit test. Checked that they can fail: without the check after canonicalization, both escape tests fail (`..`/absolute and links), so that check is the guard. On Windows a directory link is a junction (`mklink /J`, no privilege needed); a file symlink needs Developer Mode, so that one case did not run here (the test says so) and runs on Linux and macOS. `globset` matches with `*` stopping at `/` (gitignore rules would let `*.rs` match at any depth). Not done: "read before edit" (needs session state, phase 6). |
| 2026-11-12 | 3.2 | `seshat_tools::process` (feature `process`): `ProcessCommand`, `run`, `ProcessOutput`, `Outcome`, `DEFAULT_INHERITED_ENV`. The tree is killed on timeout, cancel, normal exit and when the call is dropped (a guard: `process-wrap` only does that on Windows). Nine tests run this binary as the child, plus four unit tests of the output cap. Checked that they can fail: without the job object the three tree tests fail with "the grandchild is still running". Lessons from that check: a surviving grandchild inherits the handles of its parent, so it held cargo's pipe and hung the run; and tokio reads Windows child pipes on blocking threads, so a pipe held open makes a normal runtime shutdown wait forever (the tests use `shutdown_background`; in a host, `run` still returns after the 2 s grace and one blocking thread stays until the pipe closes). Verified on Windows only: the Unix process group path has run nowhere yet, the CI on Linux and macOS is its first test. |
| 2026-11-12 | 3.1 | New crate `seshat-tools`: object-safe `Tool`, `TypedTool` (a plain `async fn run`, schema generated once with `schemars` 1 and cleaned), `ToolOutput`, `ToolContext`, `ToolRegistry`. Every failure is an output the model reads: bad arguments (serde's message), unknown tool (lists the known ones), unparseable JSON, a panic, a cancellation (the tool's future is dropped, so a tool that ignores its token still stops). A test found that serde reads a JSON array as a struct's fields in order, so the registry now requires an object (`null` counts as `{}`). The hand-written vs generated schema check left by 1.2 passes here. Clippy pedantic wants `&'static str` for literal names: an impl may return it while the trait keeps `&str`. 12 tests, 3 doc examples; 105 tests in the workspace. |
