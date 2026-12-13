## Phase 11 — Core tools (after the real runs)

Decided in [ADR 0003](../decisions/0003-core-tools-after-real-runs.md). Starts once 4.4, 10.1 and 10.2 are ticked. Every
tool goes through what is in place: HTTP through `seshat-egress`, commands through the `Executor`, files through
`paths::resolve`; outputs bounded, cancellation honoured, no secret in an output or a log.

### [x] 11.1 Web tools (2026-11-13)
`web_fetch`: a URL's page as Markdown (HTML converted, other text kept), through the egress client with the URL marked as
chosen by the model, redirects checked, size and time bounded, binary content refused or described. `web_search`: a
provider trait (Brave, Tavily, Exa, SearXNG first), results as title, URL, snippet and date, keys from the configuration
file, several providers tried in order; what works with no key is decided in the design (SearXNG on a host, or a scraper
whose terms allow it).
- **Look:** Go `internal/tools/web/search`, `internal/tools/web/fetch`, `internal/web`; `../../references/agents-cli/wayland-core`
  `crates/wcore-egress` for the model-chosen origin; `xynehq/websearch` (README) for the provider trait and the
  failover and race strategies, as ideas only (no licence file in its repository).
- **Exit:** offline tests against local servers (an HTML page converted, a redirect to a blocked host refused, a page too
  large cut and said so, each provider's answer read, a provider failing and the next one used); one opt-in live search
  and fetch.
- **Design:**
  - New crate `seshat-web`: the tools `web_fetch` and `web_search`, both read-only (they change nothing here; what they
    may reach is the egress policy's call, and a host can still `ask` before them). New dependency `htmd` 0.5
    (Apache-2.0, HTML to Markdown on `html5ever`): converting HTML well is a library's job, not a few lines.
  - `seshat-egress` gains `EgressClient::public_only`: names are resolved by a resolver that keeps only public
    addresses, and an address written in the URL is checked the same way, redirects included. A model-chosen URL can
    then not reach `localhost`, the local network or a cloud metadata address (`169.254.169.254`), even through a public
    name that resolves there. This is the guard the phase text called marking the URL as chosen by the model: the
    concrete risk it meant.
  - `web_fetch { url, max_chars? }`: `http` and `https` only; through the host's egress policy and `public_only` (a
    `local_network` switch, off by default, lets tests and local servers in); 30 s; at most 5 MiB read, as it streams;
    HTML converted to Markdown with scripts, styles, `noscript`, `svg`, `iframe` and forms left out, the title on top;
    plain text, Markdown, JSON and XML kept as text; anything else (PDF, images, archives) refused with its type and
    size; the text cut at `max_chars` (default 20,000, at most 100,000) and said so; the final URL after redirects shown.
  - `web_search { query, max_results?, allowed_domains?, blocked_domains? }`: a `SearchProvider` trait (one call, hits
    with title, URL, snippet and date). Providers here: Tavily (key), Brave (key), SearXNG (an instance's URL, no key).
    They are tried in order: the first that answers with hits wins, and the failures before it are named in the output.
    Domain filters go to the provider when it takes them (Tavily) and are applied to the hits in every case. Exa and
    Jina wait until their request shapes are checked against their documentation; a DuckDuckGo scraper is left out (its
    terms do not allow it). With no provider configured, `web_search` is not offered.
  - Output: text for the model (a numbered list for search, Markdown for fetch) and the same as `structured` data.
  - The CLI: `web_fetch` always; `web_search` with the providers of a `[[web.search]]` list in the configuration file
    (`kind`, `key_env`, `url`), or, without one, those whose variable is set (`TAVILY_API_KEY`, `BRAVE_API_KEY`,
    `SEARXNG_URL`).

### [x] 11.2 The full shell (2026-11-13)
Background commands: started with an id, their output kept in a bounded file, read later (`job_output`), stopped
(`job_kill`), given input (`write_stdin`); bounded in number, lifetime and output; they outlive a turn but not the
process; all through the `Executor`, so the sandbox applies to them too. Bash and `PowerShell` at the same level.
- **Look:** Go `internal/tools/bash` (background, job tools, poll, prompt detection).
- **Exit:** tests: a dev-server-like command left running and read twice, stopped with its tree, input written to a
  waiting command, the limits refusing one job too many, a sandboxed background command.
- **Design (2026-11-13):**
  - `process`: a `ProcessCommand` can carry an `OutputSink` (called with each piece of stdout or stderr as it comes)
    and an `InputChannel` (bytes sent while it runs reach its stdin; the pipe closes when the sender goes). The
    `Executor` trait is unchanged: a background job is an ordinary `execute` that a task awaits, so the sandbox applies.
    The sandbox client feeds the sink from its `chunk` frames and closes the channel (its protocol has no stdin), so
    `write_stdin` on a sandboxed job says the job reads no input.
  - `seshat_tools::jobs` (feature `shell`): `Jobs`, shared by the tools, started from an `ExecutorStart` (a function
    giving one executor per job: the host, or a new sandbox each time, since a sandbox runs one command at a time).
    `JobLimits`: 8 running, 32 kept (the oldest ended ones go first), a lifetime of 1 hour, 1 MiB of output kept per
    job (the oldest bytes go, and the next read says how many). The output is kept in memory, not in a file: it is
    bounded either way, and nothing has to be cleaned up. When the last `Jobs` goes, every job is stopped with its tree.
  - Tools: `bash` and `powershell` take `run_in_background` once given `Jobs` (`Bash::with_jobs`) and answer with the
    job's id; `job_output` (what is new since the last read, `wait_ms` up to 60 s), `write_stdin` (input, a newline by
    default, then what comes, `wait_ms` 500 by default, up to 30 s), `job_kill`. A wait ends early when the job ends or
    its new output ends like a prompt (`>>>`, `>`, `$`, `#`, `?`, `[y/n]`, a password question...).
  - The CLI gives both shells on Windows (bash when one is found, and PowerShell), one `Jobs` for both.

### [x] 11.3 Reading (2026-11-13)
`read_file` grows: images sent to the model as images, PDF text (behind a feature), notebooks as cells, binary files
detected and described, encodings other than UTF-8 read, long lines cut, a re-read of an unchanged file answered
shortly.
- **Look:** Go `internal/tools/files/read`, `internal/tools/files/documentreader`.
- **Exit:** tests per kind of file, each with a fixture made in the test.
- **Design (2026-11-13):**
  - The kind comes from the first bytes, not the name (a name only for notebooks, which are JSON): text, image (PNG,
    JPEG, GIF, WebP), PDF, notebook, or binary.
  - Images: sent as an image block after a line with the kind, the size and the dimensions read from the header;
    over 5 MiB refused with that line. Not resized: that needs an image crate, left for when a model asks for less.
  - PDF (feature `pdf`, `pdf-extract` 0.12, MIT): the text page by page, each page after a `[page N]` line, numbered
    like a text file so `offset` and `limit` work; a PDF with no text (a scan) says so. Without the feature, the PDF
    is described and refused.
  - Notebooks (`.ipynb`): each cell as `[cell N, code]` or `[cell N, markdown]`, its source, then its text outputs
    (images and HTML named, not sent), numbered the same way.
  - Binary: named when its magic is known (ZIP and the office files built on it, gzip, 7z, tar, SQLite, ELF, PE,
    Mach-O, WebAssembly, audio and video), else described as binary; never decoded.
  - Text: UTF-8 (a BOM is dropped), UTF-16 with a BOM, and otherwise Windows-1252, the first line saying which;
    long lines cut as before.
  - A re-read of a file unchanged since the last read (same range, same length, same content hash) gets a short answer
    naming the range; asking a second time gives the content again, since the first read may have left the context
    (a compaction, a sub-agent sharing the tools). Up to 256 files remembered, per `ReadFile`.

### [x] 11.4 Writing and editing (2026-11-13)
`edit_file` matches with tolerance (spacing, quotes) and says clearly what did not match; several edits in one call;
`apply_patch` for changes across files; a file that changed since it was read is not overwritten; line endings and a BOM
kept; writes atomic.
- **Look:** Go `internal/tools/files/edit` (fuzzy), `internal/tools/files/patch`, `internal/tools/files/write`.
- **Exit:** tests: each tolerance and its limits, a patch over three files applied or refused whole, a stale file
  refused, CRLF and BOM kept.
- **Design (2026-11-13):**
  - `fs::FileStates`, shared by the file tools `fs::register_all` makes: the content hash of each file as the model
    last saw it (read, written, edited, patched). Writing over a file whose content no longer has that hash is refused:
    read it again. A file never seen may be written: the rule guards against a stale view, not a missing one.
  - Text is edited without its BOM and with LF line ends, then written back as it was: the BOM kept, CRLF kept when
    most lines had it. `write_file` over an existing file keeps both too. Non-UTF-8 text is refused, as before.
  - Writes are atomic: a temporary file next to the target, flushed, given the old file's permissions, renamed over it.
  - `edit_file` tries, in order: the exact text; straight and curly quotes as one (the file's quote style then given
    to `new_string`); whole lines with trailing spaces ignored; whole lines with indentation ignored (`new_string`
    re-indented by the same shift). A tolerant match must be unique too, and the answer says which tolerance was used.
    When nothing matches, the answer shows the closest lines and how alike they are (from 60 %), not a guess applied.
    `edits` takes several edits, applied in order on the result of the one before, all or none.
  - `apply_patch`: the `*** Begin Patch` format (Add, Delete, Update with `@@` sections, `*** Move to:`,
    `*** End of File`); each section matched from where the last one ended, exactly, then with trailing spaces, then
    with all spacing ignored. Every file is checked and computed before any is written; if a write fails, those
    already written are put back.

### [x] 11.5 The debt the journals list (2026-11-14)
Long-term memory wired into the CLI (opt-in); spans for graph nodes and children's costs added to their parents';
`write_file` and `edit_file` through the sandbox when one is set; MCP's standing GET stream and session `DELETE`; one
convention for opt-in live tests (AGENTS.md says `SESHAT_LIVE_TESTS=1`, the code uses one variable per provider); the
facade crate `seshat` when a second host needs it. CI first runs when the repository gets a remote.
- **Exit:** each item done with its test, or moved to a later step with the reason written.

### [x] 11.6 PDF with structure (2026-11-13)
Added on 2026-11-13 at the owner's request, done before 11.5. `read_file`'s PDF text gains tables, headings and columns,
and says which pages are scans, without losing the text layer of scanned pages.
- **Look:** `rag-testpack/pdfbench-rs/FINDINGS.md`, the measure that chose it: `pdf-inspector` 1.25.2 (MIT) alone
  ties `pdf-extract` on digital PDFs (97 %) and writes real tables (28 of 28 found), but leaves scanned pages empty
  (5 % against 15.5 %); the mix of both ties on text (70.3 % of ExtractBench) and never panicked.
- **Design:** feature `pdf` brings both crates. Each page comes from `pdf_inspector::extract_pages_markdown_mem`;
  a page it flags as needing OCR takes its text layer from `pdf-extract` instead, under a `[page N, scanned: its text
  layer]` line (or `[page N, scanned, no text]`); the first line counts the scanned pages. If `pdf-inspector` fails
  or panics, the whole file falls back to `pdf-extract` as before. Both calls stay behind `catch_unwind`.
- **Exit:** tests with PDFs made in the test: a ruled table read as a Markdown table, a scanned page (an image under
  invisible text) read from its layer and named, a page with nothing named, the fallback when `pdf-inspector` cannot
  read the file; the 11.3 PDF tests still pass.

### [x] 11.7 The file tools keep out of `deny_read` (2026-11-14)
Added on 2026-11-14 at the owner's request, from the 11.5 journal: the sandbox's `project` profile keeps some folders
unreadable for commands, but `read_file`, `grep` and the other file tools run in the host and read them anyway.
- **Design:** `FileStates` (what the file tools share) gains the folders they must keep out of:
  `FileStates::default().denying(folders)`, each folder made absolute against the working directory when relative and
  canonicalized when it exists. A path inside one is refused by `read_file`, `write_file`, `edit_file` and
  `apply_patch` (`... is in a folder kept out of reach`), and left out of what `list_dir`, `glob` and `grep` walk, so
  its names and contents never show. `ListDir`, `Glob` and `Grep` take `with_states` like the others;
  `fs::register_all_with(registry, states)` registers the six with one set. The CLI fills it from `[sandbox] deny_read`
  whenever the list is set, whatever the profile.
- **Exit:** tests: each tool refusing or hiding a denied folder, a link into it refused, a relative entry, the other
  files still read; the CLI passing its list.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-13 | 11.1 | New crate `seshat-web` (its own crate, not a feature of `seshat-tools`: that crate keeps the local tools, and the web brings providers, keys, a browser later and network dependencies, like MCP, skills and the sandbox; kept so on 2026-11-13): `WebFetch` (`web_fetch`) and `WebSearch` (`web_search`) with the `SearchProvider` trait and Tavily, Brave and SearXNG; `seshat-egress` gains `EgressClient::public_only` (a resolver that keeps public addresses only, and the same check on addresses written in a URL and on redirects). The CLI offers `web_fetch` always and `web_search` with `[[web.search]]` or the usual variables. New dependency `htmd` 0.5 (Apache-2.0). 17 tests: address kinds, local hosts in a URL, HTML to Markdown, content types, the main part kept without menus, a page after its redirect, text kept and other content refused, pages cut by characters and by bytes, the egress policy and local addresses refused with nothing sent, each provider read, a failing provider handing over, domain filters, the CLI settings and which tools it offers. Checked: no literal check, scripts kept, the first failure ending the search, blocked domains kept, no byte limit and `web_search` without a provider each fail a test. Real runs: the live test (Tavily, then a fetch of the first hit) first showed Wikipedia's menus filling the first 2,000 characters, so `nav`, `header`, `footer` and `aside` are left out and a page's `<main>` (or `<article>`) is converted alone; then `seshat-rs` on z.ai with Tavily, asked Rust's latest stable version, searched, found the home page silent, checked the blog and GitHub releases in parallel and answered with both sources: 3 model calls, 14,439 tokens in, 617 out, 19.3 s. 382 tests counted. Not done: relative links stay relative, the charset is taken as UTF-8, Exa and Jina are not here, there is no browser for pages built by JavaScript. |
| 2026-11-13 | 11.2 | `seshat_tools::jobs` (feature `shell`): `Jobs` with `JobLimits` (8 running, 32 kept, 1 hour, 1 MiB of output each) and the tools `job_output`, `write_stdin`, `job_kill`; `bash` and `powershell` take `run_in_background` with `Bash::with_jobs`. `process`: `OutputSink` and `InputChannel` on a `ProcessCommand`, the input fed apart from the pipes so the last output is not held back; the `Executor` trait is unchanged, and the sandbox client feeds the sink and closes the input. The CLI gives one new sandbox per background job (a sandbox runs one command at a time) and, on Windows, `powershell` beside `bash`. The output is kept in memory rather than in the file the step named: bounded the same, nothing to clean up. Tests (the test binary plays the shell: a dev server, a process tree, a program that asks): a server read twice (only the new lines the second time, all of them with `from_start`), a killed job whose grandchild stops writing, input answered and the wait ended by the next prompt (with an accented line), one job too many refused and the lifetime ending a job, jobs stopped when their owner goes, a job through a stand-in sandbox (its refusals shown, its input refused), and with the fake sidecar one sidecar per job, a kill leaving the other running. Checked: no prompt early exit, no stop on drop, a read that does not move on, no running limit, the input never piped, `job_kill` not cancelling, chunks not sent and the input kept by the sandbox each fail a test. Real run: `seshat-rs` on z.ai (glm-5.3) started a `tick` loop in the background, read ticks 1 to 4 then 5 to 14, stopped it, and said what it saw: 5 model calls, 12,956 tokens in, 447 out, 33.5 s; and the real `seshat-sandboxd` (strict, degraded on Windows) ran a job in a sidecar of its own, its first line read while it ran, `job_kill` stopping it in 54 ms (a `ping` first used there ended at once: the profile cuts the network). The chat budget test went from 3,000 to 4,000 tokens: the instructions and tools now take about 1,900 before any message, and the last 6 messages are always kept. 393 tests counted. Not done: a job does not survive the process (by design), a sandboxed job takes no input (the protocol has none), no list tool (an unknown id lists the jobs), and the limits are not in the configuration file yet. |
| 2026-11-13 | 11.3 | `read_file` moved to `fs/read.rs` and grew: the kind from the first bytes (a name only for notebooks); PNG, JPEG, GIF and WebP sent as an image block after a line with the dimensions read from the header (5 MiB at most, not resized); PDF text page by page behind the feature `pdf` (`pdf-extract` 0.12.1, MIT, chosen over `lopdf` alone because it does the text layout; its panics on damaged files are caught), a PDF with no text called a scan; notebooks as cells and text outputs; about 25 binary kinds named by their magic (ZIP and DOCX/XLSX/PPTX, SQLite, executables, audio, video...); UTF-16 with a BOM and Windows-1252 read, the first line saying so; a re-read of an unchanged file (same range, length and content hash) answered shortly once, then in full, only successful reads remembered (256 files, shared by clones). New dependencies: `base64` for `fs` (already in the workspace), `pdf-extract` for `pdf`; the CLI turns `pdf` on. `seshat-model` (Codex): a tool result with images is now sent as `input_text` and `input_image` items instead of dropping the images (the shape from `references/agents-cli/codex` `FunctionCallOutputContentItem`). Tests, fixtures made in the test: encodings, an image read under two names and its size limit, a notebook with stream, result, image and error outputs, binary kinds, a two-page PDF built by hand, a scan and a damaged PDF, the PDF refused without the feature, the re-read rules; unit tests for magics, dimensions of the four formats and Windows-1252. Checked: UTF-16 taken for binary, Latin-1 for Windows-1252, no image block, no image limit, the hash ignored, the short answer forever, failed reads remembered, notebook outputs dropped and a scan taken for text each fail a test. Real runs: on ChatGPT (gpt-5.6-sol) a 96x64 PNG was described as a red band on the left and a blue one on the right, and a scanned invoice was reported as having no text (checked: no font, one image); on z.ai a real IRS Schedule K-1 PDF was read with its exact title and figures, and the second read got the short answer (3 model calls, 134 s, the part taken by extraction in a debug build not measured). 405 tests counted. Not done: images not resized, no OCR of scans, UTF-16 without a BOM taken for binary (its zeros), PDF pages not readable by page number (lines only), encrypted PDF refused as unreadable. |
| 2026-11-13 | 11.4 | Before it, `grep` moved into `fs` (`fs::Grep`, c3d2209; the feature `search` now turns `fs` on). New in `fs`: `text.rs` (`FileStates`, shared by the tools `register_all` makes; `Text`, a body with LF ends and how to write it back with its BOM and CRLF; `write_atomic`, a temporary file renamed over the target), `matching.rs` (exact, then quotes, then trailing spaces, then indentation with the new text shifted; the closest lines when nothing matches, scored by common start and end of each line, cheap enough for any file), `patch.rs` (`apply_patch`: Add, Delete, Update with `@@` anchors, Move, End of File; planned whole, written after, put back if a write fails). `edit_file` takes `edits` too (in order, all or none) and says the line and the tolerance of each; `write_file` keeps an existing file's BOM and line ends; `read_file` tells `FileStates` what it read. Tests: each tolerance said, a wrong word answered with the closest lines and the first difference, a match that is not unique refused (exact and loose), two edits in order and a failing second leaving the file as it was, a three-file patch applied and the same refused whole, a write failing mid-patch with the first file put back, a move with trailing spaces tolerated, a stale file refused by the three tools then accepted after a read (and after the tools' own writes), BOM and CRLF kept by edit, write and patch, no temporary file left; unit tests for the matcher, the patch reader and the sections. Checked: the stale check, `read_file` not recording, CRLF, BOM, `write_file` ignoring the style, quotes, the quote style, the indentation shift, the closest lines, the undo, tolerant sections and all-or-none edits each fail a test when broken. Real run on z.ai (glm-5.3): one `apply_patch` added `mul` to a Rust file, deleted a file and created another, then one `edit_file` with two edits changed a BOM+CRLF file, both kept (4 model calls, 15.1 s). Two old answers changed in `tests/fs.rs`: the tool list and the text of `edit_file`. 423 tests counted. Not done: atomicity itself is not tested (it needs a crash), a mixed CRLF/LF file is written back all one way, a file never read may still be overwritten (by design), non-UTF-8 text cannot be edited. |
| 2026-11-13 | 11.6 | Chosen by a measure (`rag-testpack/pdfbench-rs/FINDINGS.md`): ExtractBench 252 PDFs, pdf-extract 70.3 % with 17 panics, pdf-inspector alone 66.8 % (it leaves scanned pages empty: 5 % against 15.5 % on scans), the mix 70.3 % and no panic; generated tables 28 of 28 found as Markdown tables against 0. `read_file` now takes each page from `pdf_inspector::extract_pages_markdown_mem` and, for a page it flags as needing OCR, the text layer from `pdf-extract`, named `[page N, scanned: its text layer]` or `[page N, scanned, no text]`, the first line counting them; when `pdf-inspector` fails or panics, `pdf-extract` reads the whole file. New dependency `pdf-inspector` 1.25.2 (MIT) in the feature `pdf`: it writes tables, headings and columns, which we should not write ourselves; cost measured alone: 148 s release build, 8.7 MB, 102 crates (pdf-extract: 65 s, 1.8 MB, 71). Tests, PDFs made in the test: a ruled table read as `|Fruit|Amount|`, `|Apples|12|`, `|Pears|7|`; a typed page, a scanned page (an image under invisible text) read from its layer, an empty scan named; the fallback read without the inspector (unit test). Checked: scanned pages kept empty, no fallback, pdf-extract alone, scans not counted and an empty scan not named each fail a test. Real run on z.ai: a scanned 2009 tax statement was called a scan and its payer and recipient read from the layer; the first row of a budget appendix table came with its columns (105, 118, 120, checked with `pdftotext`): 3 model calls, 15.7 s. 426 tests counted. Not done: no OCR of scans without a layer, encrypted or very large PDFs and memory not measured, `pdf-inspector`'s rayon threads run under the tool's blocking thread. |
| 2026-11-14 | 11.5 | Done, one commit each: live tests (086211b): ordinary tests that return unless `SESHAT_LIVE_TESTS=1`, then need their variables and fail when one is missing, no more `#[ignore]`; AGENTS.md says so, the OpenAI one passed against z.ai. Memory in the CLI (0a39e1a): `[memory] enabled = true` keeps it in the sessions file; a run recalls for its prompt, a chat for its first line (the agent is built then), a finished chat is read by the extractor; a real chat on glm-5.3 first failed to keep anything (one entry of its answer was a bare string, which failed the whole answer), so entries are now read one by one; then a second chat wrote Rust with English comments and no emoji without being told. Spans and costs (4312103): `ToolOutput::cost`, added by the agent to its outcome, filled by `AgentTool` with its child's, so a parent's cost includes its children's; each graph node runs in a `seshat.graph.node` span (node, step) with an agent node's run under it. MCP (1eb2e82): a standing GET stream once the session is agreed, reopened after it ends, stopped on 405 or 404 or three empty tries or when the transport goes; dropping the transport sends the session DELETE in the background. Each checked by mutations (3 memory, 3 spans and costs, 3 MCP). Moved, with the reason: `write_file` and `edit_file` through the sandbox: the sidecar protocol 1.1 carries commands only and the sidecar lives in `../../seshat/seshat-runtime`, which this project may not change; the file tools stay within the working directory by `paths::resolve`, the strict profile's boundary; the gap that remains is the `project` profile's `deny_read`, which `read_file` and `grep` do not honour yet (next debt). The facade crate `seshat`: no second host needs it. CI: still no remote. 435 tests counted. Not done: the DELETE may not leave when the process exits at once, the standing stream does not send `Last-Event-ID`, memory has no command to list or forget what it keeps. |
| 2026-11-14 | 11.7 | `FileStates` gains `denying(folders)` (relative ones from the working directory, canonicalized when they exist, so a link into one is caught); `reach` refuses a path inside one for `read_file`, `write_file`, `edit_file` and `apply_patch` (every path a patch touches, a move's destination included), and the walk of `glob` and `grep` and the listing of `list_dir` leave it out, so neither its names nor its contents show; a link to it still shows as a name in `list_dir`, never followed. `ListDir`, `Glob` and `Grep` take `with_states`; `fs::register_all_with(registry, states)`. The CLI fills it from `[sandbox] deny_read`, whatever the profile. Two tests that built `Glob` and `Grep` field by field now set the field after `default()` (a private field forbids `..Default::default()` outside the crate). Tests: each tool refusing or hiding the folder, a `..` path, a move into it, a junction into it, an absolute entry, nothing denied when the list is empty; the CLI test runs with `SESHAT_SANDBOXD` and passed against the real sidecar (strict profile). Checked: nothing refused, the walk or the listing showing it, a move into it, a relative entry not joined and links not resolved each fail a test. 439 tests counted. Not done: shell commands are confined only by the sandbox itself (its `project` profile), not by this list. |
