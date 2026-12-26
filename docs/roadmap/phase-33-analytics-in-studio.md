# Phase 33 — Analytics inside Studio: a place of its own, with its own agent

Status: **proposed 2026-12-21** (design in `reflexion/13-data-formulator-reading.md`, sections 7 to 11, outside this repository). Asked by the
owner after the rehearsal of the phase 32 edition: adapting the general chat gives mediocre analysis. This phase replaces the edition with a
**place of its own inside Studio**, and the phase 32 installer stays as it is. One step at a
time (`AGENTS.md`); the owner confirms each step's design before code.

## 1. Decisions (by the owner, 2026-12-21)

1. **One app.** Studio stays the general app with its main agent unchanged, plus what everyone gains (automatic skills and system programs, the
   data engine, extra generative-UI blocks). Analytics is an entry of the rail, an icon under the "+" of new chat. The edition flag and the second
   installer go away when this lands (the phase 32 installer is temporary).
2. **Its own agent**: a specialised prompt and a small tool set (at most eight base tools, the rest through skills), built from the reading of
   Data Formulator (MIT): tools gather, actions commit one at a time, `ask_user` pauses, a plain-text answer ends the run.
3. **Two views of one list of steps**: *Thread* (Data Formulator's map and canvas) and *Notebook* (cells that name their language: SQL, Python,
   later R if it is installed). The person chooses.
4. **The model sees the data by default.** Two levels, per project: *open* and *on request* (a card of its own for data asks to show rows).
   No blind "confidential" level: for data that must not leave the machine, use a local model. Sensitive columns are masked by default
   (detected by heading, unmasked per column). With a cloud model the page says once that rows leave for the provider. The page never says the
   app is secure or compliant.
5. **Extras on by default**: shell inside the sandbox (no network), file writing limited to `rapports/` and the result folders, web search. Each
   can be removed in the Analytics settings.
6. **Reports** through skills (PPT Master, the Anthropic `docx`, `xlsx`, `pptx`, `pdf` skills); the engine's own `create_report` stays as the
   fallback.
7. Charts: our own, as in phase 32, unless a later step weighs Flint again. Tests use synthetic data only.

## 2. Steps

- [x] **33.1 Begin an analysis from a project** (2026-12-21). One concept, the project (a Studio project is a folder with its sessions). The input of
  a project's overview has a *Conversation / Analysis* switch; an analysis is a session the host marks with the source `analytics` (a field the
  host already keeps: no Rust change). The sessions list of a project (overview and tab) shows an analysis with a chart icon. The rail entry
  "Analytics" under the "+" is a shortcut: the analyses of every project in one list, an invitation to open Projects when there is none. A first
  design (a home with "data project" cards and its own "New analysis" button) was tried in the real window and dropped the same day: it made a second
  world beside the projects. Data Formulator has no projects (one workspace), so nothing is taken from it here. *Checked*: tsc, 367 tests, the
  first design in the real window with a model (a session started there appeared in the list). *Where*: `pages/projects/detail/OverviewTab.tsx`,
  `SessionsTab.tsx`, `pages/analytics/index.tsx`, `lib/analyticsHome.ts`.
- [ ] **33.2 The analyst agent** (design 2026-12-21, to validate before code). What the host already has: *agent presets* (`turn/agents.rs`: a persona
  added to the system prompt, a tool allow-list, an MCP-server filter, a skill list, a turn limit), the session `source` (33.1), `ask_user_question`
  and the skill loader as ordinary host tools. So the agent is a **built-in preset**, not a new loop. Four sub-steps, each shipped and checked alone:
  - [x] **33.2a The analyst profile of the system prompt** (2026-12-21; `Profile::Analyst` and four texts in `agent-prompt`, the built-in preset `analyst` chosen by the host for a session whose source is `analytics`, a stored preset of that slug overrides it; 6 new tests; clippy `--all-features` and doc clean, tests of both crates pass). (Corrected the same day: the general agent's prompt is not a persona text, it is built by the
    `agent-prompt` crate from a *profile* (`Code`, `Chat`) and sections, some of them shown only when a tool is in the list.) Add `Profile::Analyst` there:
    `role_analyst.md`, `situations_analyst.md` (the table "what to do in each situation" with `describe`, `query`, `run_python`, `chart`, `sample`,
    `remember`, `ask_user_question`, `skill`), `verifying_analyst.md` (check a figure against the data, state the filter and the denominator, say what could not be
    checked), and a section `analysis.md` that carries the contract of Data Formulator (tools gather, actions commit one at a time, `ask_user_question` pauses, a plain
    answer ends the run), the language of the person, and what the model may see. Plans, delegation, safety, answering and the runtime context are the
    existing ones (the chat versions where they differ). In the host, `prompt_input` picks `Profile::Analyst` for a session whose source is `analytics`
    (today: `Code` in a project, else `Chat`). A built-in preset `analyst` carries what a prompt cannot: the tool allow-list and the MCP-server filter (the engine's
    tools, the host's ask/skill tools, and the extras of section 10). *Exit*: `agent-prompt` tests (the analyst prompt names its tools only when they are
    in the list, is a pure function of its inputs like the others, never claims a tool that is absent); `seshat-host` tests (an `analytics` session builds the
    analyst prompt and tool list, another session does not); a real run, with the prompt read back.
  - [x] **33.2b The engine's tools reshaped (all but `run_python`)** (2026-12-21). Done: the folder opens and imports by itself (new or changed CSV, Excel and Parquet files, `.analytics/sync.json`), Parquet read with its types, `describe` (tables, results, notes; with `table` the profile), `sample` (rows only at the `rows` level, people masked), `remember` (`.analytics/memoire.md`, one short fact), `chart` (bar, line, histogram, box: a derived result the page draws), masking of person-named columns in every view; `open_project`, `import_files`, `list_results`, `mark_sensitive`, `profile` leave the tool list; the skill `analyste-donnees` is deleted and removed from data folders by a seed bump (also `shape` to `rows` in Studio). 36 engine tests, 372 page tests, 69 shell tests. **`run_python` is not done**: it runs model-written code, and the engine runs outside the sandbox, with the person's rights. It must not be offered as sandboxed when it is not: see 33.2b2. Original text: to section 10: `describe`, `query`, `run_python` (variables kept during the session, results and figures
    stored), `chart`, `sample`, `remember`; `open_project`, `import_files`, `list_results`, `mark_sensitive` go (the folder is the session's project and
    the page imports). The engine reads **Parquet** too (DuckDB reads it natively, with column types kept), and JSON lines when cheap, besides CSV and Excel. Engine tests, synthetic data only.
  - **33.2b2 `run_python` in the sandbox** (to design with the owner): the worker process that keeps the variables of a session runs through the host's sandbox (no network, the project and the results folder only), not in the engine's own process.
  - [x] **33.2c The engine in Studio** (2026-12-21; `main.mjs` seeds the engine and starts its environment for Studio itself, `rows` by default and `shape` only in the Analytics edition; Studio's package ships `analytics-engine` and `uv`; shell tests pass). *Checked in the window*: an analysis session in a project ran the engine (a stored table, a chart, the right figures: Atlantique 1,251 / 246 / 19.7 %). *Found*: (1) the data folder used had been seeded by the Analytics edition with `--privacy shape` and still holds the skill `analyste-donnees`, whose text ("values are hidden", `open_project`...) overrode the analyst prompt: the model refused to quote a figure it could see. 33.2b must retire that skill from Studio (the profile replaces it) and a seed bump must move a Studio settings file from `shape` to `rows`. (2) The Python environment is made at the first start for everyone; making it at the first analysis instead is an option if the download weighs. (3) The prompt actually sent was not read back in the window, only proved by the host tests.  Original text: Today the engine is put in place only by the `analytics` edition (`seedAnalytics`, its Python environment made at
    first start). Do it for Studio itself (the engine and `uv` shipped, the environment made in the background), so the preset has its tools without the
    edition flag; the flag then has one less use (33.7).
  - **33.2d The permission to see rows** (the data card of section 9) is 33.5, not here: 33.2 runs at the *open* level.
  *Open question*: does the analyst turn on the project's own brief and board (26.7/26.8) as any project conversation does? Proposed: yes, they are part of the
  project (they are added after the prompt whatever its profile).
- [x] **33.3a The Analytics home** (2026-12-21; design settled with the owner after running Data Formulator beside it). Done, except the sample data (nothing shipped yet: where to copy it is still to decide). It has the look of the general start page (centred, same input and chips, waves), its own mark (ring, bars, rising line) and the name Seshat Analytics above the question; `copy_data_files` in the Electron shell copies sent files without overwriting. The page replaces today's list:
  1. A title, one line, and a **large question box** in the middle.
  2. A chip on the box, **"In: <project> ▾"**, names the project (a folder) the question is asked in. **Until a project is chosen the box is greyed** (owner's decision) and one button, "Choose or link a folder", stands in its place; no project is created behind the person's back.
  3. **Add data**, a line under the box: send files (CSV, Excel, Parquet; copied into the project), link a folder (this creates the project); a database later.
  4. **Recent analyses** under it (what the page lists today), each opening its session.
  5. **Sample data** (not done yet): our synthetic consultations, to try without bringing anything.
  The rail of Studio plays the part of Data Formulator's own icon column: nothing of it is copied.
- **33.3 The Analysis page** (design settled with the owner 2026-12-21, after looking at Data Formulator's workspace; replaces the Thread / Notebook idea). The conversation is itself the notebook: its steps are cells (a query's SQL, later Python), each with its result table and chart in line, and the agent's text between them. The side panel on the right (Studio already has one, with the Word, PowerPoint and PDF previews) has three uses, as modes of one panel:
  1. a **table viewer**: a click on a result, above all a long one, opens it on the right to scroll, the conversation keeping a short preview;
  2. a **dashboard** in the way of Power BI: tiles (charts, tables, key figures) placed and moved freely from the results of the analysis. It is filled both ways, the owner's choice: the agent **proposes a structure and layout**, the person changes it by hand (pin, move, remove) or asks the agent to change it;
  3. a **presentation** mode (slides, like the PowerPoint panel), replacing or completing the dashboard when a report is prepared (ties in with 33.6).
  Branches (take a step back and go another way, like Data Formulator's second thread) come later: they need a session copy, so a host decision.
  - [x] **33.3b Cells in the conversation and the table viewer** (2026-12-21): a query is a cell (title, rows and id, the SQL in a code block, then the table and chart); a button opens the whole result in the side panel (new panel kind `analysisTable`: typed columns, numbers right-aligned, header and row numbers kept in view, rows drawn by chunks of 200 as the end is reached). Second pass after the owner's look (2026-12-21): a cell is edge to edge of the conversation with no frame (a wide table scrolls sideways), a small gap between the query and its result, the SQL in the theme's code colours, 10 rows at most with a "N more rows" line, the whole table is the click target, and column headers carry a kind icon (123 / Abc / calendar) like Data Formulator. Tried in the window on a synthetic 600-row file: a 186-row result opened and scrolled to its last row. Finding: a data folder seeded by an older build kept running that build's engine (old tools); `repointEngine` now moves the `analytics` entry to this build's engine at every start, only when it is ours.
  - [x] **33.3c The dashboard**: tiles, drag and resize, pin from a result, the agent's proposed layout and the person's changes (hand or by asking).
    Design (owner-approved 2026-12-21): the dashboard is the second mode of the right panel (conversation on the left, tiles on the right).
    - **Tiles**: a key figure, a chart or a table; each keeps the id of the stored result it reads (`r_8`), so figures are never retyped.
    - **Pin**: an icon under each result in the conversation puts it on the dashboard as a tile, so it can be built by hand while analysing.
    - **Propose**: a button asks the agent for a first structure and layout from the results so far; the person then changes it by hand or by asking in the chat ("add a tile per district").
    - **Edit mode**: move and resize tiles on a 6-column grid, remove them; outside edit mode the dashboard is read-only. Small home-made grid, no new dependency.
    - **Storage**: one dashboard per project at first, a file of the project (`.analytics/dashboards/<name>.json`: tiles with result id, kind, x, y, w, h); reopens with the project.
    - **Agent tool**: engine tool `dashboard` (create / change tiles and layout).
    - **Update**: a "Recompute" button re-runs the stored queries of the tiles, without going back through the agent.
    - Presentation mode stays in 33.3d.
    - [x] **33.3c1 Engine** (2026-12-23): `dashboard` tool (read, add, change, remove, start over; one bad entry refuses all), 6-column placement without overlap, `.analytics/dashboards/dashboard.json` (ids, titles, positions, no value). A tile reads its own copy of its result (`d_N`), so recomputing never changes what an earlier answer showed (`r_N`). `recompute_dashboard` runs the tiles' queries again and names those that fail; it is not an agent tool, the app calls it (33.3c2).
    - [x] **33.3c2 Panel**: the second mode of the right panel (grid, pin, propose, edit mode, recompute; how the app reaches the engine for them). Done 2026-12-23, tried in the window on the synthetic file: pin, move, resize, recompute, the layout kept after a restart, and a model's own proposal (7 tiles, after the owner's approval of the tool). A chart fills its tile without a second frame or title (a long bar chart scrolls); pinning a pinned result only opens the dashboard. Not tried by hand: removing a tile (covered by the engine's tests). An analysis also has a Dashboard icon in the title bar (the panel finds the project from the conversation's folder; the engine's `locate` opens and imports nothing).
  - [x] **33.3e The dashboards page** (design approved by the owner 2026-12-23): a rail entry under Analytics, the dashboards of every project as cards (title, project, tiles, a preview of the layout, no value), and a full page for one of them without its conversation (recompute, edit, open its analysis). Done 2026-12-23, tried in the window: the list and a card opening the full page. The same day, at the owner's request: its chat button opens the latest analysis of the project at the left of the page (a second click closes it) instead of leaving for the conversation; and the owner tried it with a request that changed the board.
  - [x] **33.3d The presentation mode** of a dashboard, brought forward on 2026-12-23 (design approved): full screen from the page or the panel, the whole board first, then one tile at a time with the arrows, Escape to leave. Presenting a report stays with 33.6. Done 2026-12-23; the owner tried it in the window.
  - [x] **33.3f Conversations and analyses apart** (2026-12-23, the owner's request): the tasks panel and its history list conversations outside Analytics and analyses (of every project) inside it, where its button reads "New analysis"; the search finds both and marks an analysis with its icon; a project's page keeps both. Tried in the window: both panels.
- [ ] **33.10 The dashboards page on Superset's model** (plan approved by the owner 2026-12-24). The page of Apache Superset (list, view,
  edit mode) written in our own code over our engine, with the agent; the multi-user parts (accounts, roles, publication, mail
  reports) are left out. Steps: several boards and the list page; edit mode (12 columns, elements, undo, save); Flint and ECharts
  charts with a menu per tile; filters; export.
  - [x] **33.10a Several boards per project and the list page** (design approved 2026-12-24). One file per board,
    `.analytics/dashboards/<id>.json` (title, favourite, dates, tiles; never a value); the single `dashboard.json` becomes the first.
    Create, rename, duplicate (with its copies of results), delete (after a confirmation; the layout moves to `dashboards/removed/`),
    favourite. The page: search, sort, project and favourite filters, cards or list, selection to delete several; an empty board is
    listed. The agent's `dashboard` tool takes `board` (the latest changed when absent, `new` for another); pinning asks which board
    when there are several; the right panel has a board selector.
    *Coded 2026-12-24* (engine 45 tests, page 393). Seen in the window: the single file became the first board, cards and list,
    duplicate, rename, favourite, a new empty board, the panel selector, the pin menu opening. The owner tried the deletion (one
    and several) and the choice of a board in the pin menu.
    The list page was then laid out like the Projects and Skills pages (full width, search, filter pills, cards with a sketch of
    each board), approved by the owner 2026-12-24.
- [x] **33.10b Edit mode: twelve columns, a draft, undo and redo** (design approved 2026-12-24). The grid goes from 6 to 12
  columns (older dashboards are converted on read); edit mode uses `react-grid-layout` (MIT), with resizing from every side; nothing
  is written before "Save"; undo and redo (50 steps); leaving with changes asks; a save over a dashboard changed meanwhile asks.
  *Coded 2026-12-24* (engine 47 tests, page 393). Seen in the window: the converted dashboards look as before, a tile removed,
  undone, redone and saved, the question on leaving. Left to try by hand before the tick: moving, resizing, typing a title. Checked by the owner in the window, 2026-12-24.
- [x] **33.10c The edit panel.** In edit mode, a column beside the grid: the results already computed in the project
  (search, sort by recent, name or type, those already on the board marked) and the elements Heading, Text (Markdown)
  and Divider; dragged onto the grid or added at the bottom with "+". A tile's background is solid or transparent. The
  agent's `dashboard` tool places the same elements and is told to write no figure in them. Coded 2026-12-24; tried in
  the window by the "+" buttons, a text written and saved, and the presentation; left to try by hand: dragging from the
  panel onto the grid. Checked by the owner in the window, 2026-12-24.

- [x] **33.11 The dashboard on a page, slice A** (design approved 2026-12-24, after Power BI's canvas). The full view
  draws a page of 1280 by 720, fitted in the window on a darker desk, further pages under it; a grid of 24 columns and
  fine rows (older boards are converted on read, same picture). One toolbar line without a back arrow; a flush dock at
  the right holds Data, Insert and Chat. A tile is moved from anywhere, chosen by a click, then moved and resized by
  the arrows, duplicated (Ctrl+D) or removed (Delete); words are written by a double click or the pencil. Coded
  2026-12-24; tried in the window: the page, the dock, duplicate, the chat, discard; left to try by hand: moving by the
  pointer and the arrows, resizing, a drop from the dock, the narrow panel beside a conversation.

- [x] **33.12 Pages and the Format pane** (slices B and C of the same design, asked 2026-12-24 after the owner saw
  slice A did not show the page as designed). The page is a sheet told from its desk and always seen whole; a dashboard
  has pages, tabs at the foot (add, rename, remove), and taller older boards are cut into pages on read. The Format tab
  sets a tile's text size, bold, italic, alignment, title, background, border and page. The presentation walks page by
  page. Coded 2026-12-24; tried in the window: the pages, the Format tab, centring, discard, the presentation's first
  page; left to try by hand: adding, renaming and removing a page, moving a tile to another one.

- [x] **33.13 The full page is always edited** (asked 2026-12-24). The dashboard page opens with its dock and pages;
  no edit button. The toolbar always holds undo, redo, present, recompute and chat; "Save" and "Discard" show only
  while something is not saved, and saving stays on the page. Recompute saves first. Beside a conversation the panel
  keeps its show and edit modes. Coded 2026-12-24; tried in the window: a change, save, the icons going.

- [x] **33.14 A free page, as on a slide** (asked 2026-12-24: tiles were pushed aside and moving was stiff). A tile is put
  anywhere, over another one too, with alignment guides (Alt leaves them), eight handles, bring to front and send to
  back, position and size written in the Format tab; it stays inside the page. The page is white by default, dark on
  demand. Crowded axis names are thinned. `react-grid-layout` is gone. Coded 2026-12-24; tried in the window with real
  mouse events: moving over a tile, guides, resizing, the page's edge, saving; left to try: the dock's drag onto the
  page, the dark page, the thinned axis names.

- [x] **33.15 The agent keeps to the same page** (asked 2026-12-24). The `dashboard` tool is told the page (24 columns by
  22 rows) and never goes past it; it has the person's settings: free places, `z` to stand over another tile, words and
  frame, page names, page colour. The same tool serves a conversation of the Analytics page. Coded 2026-12-24; tried with a
  model in the window: two pages, line, bars, histogram and box plot, all inside the page.

- [x] **33.16 An automatic chart draws what compares** (seen 2026-12-24: the least respected criterion drew 120
  controls everywhere). Without a chart asked for, a rate column is drawn when there is one, else the first that varies.
  Coded 2026-12-24, unit tests only.

- [x] **33.17 Read as a report** (seen in the agent's trial, 2026-12-24): a text tile keeps the height of a line; axis
  names that read as identifiers are spelled out and the agent is told to name columns in the person's language; the
  histogram's count follows the language; a key figure has its thousands apart. Coded 2026-12-24, seen in the window.

- [x] **33.18 Documents drawn faithfully everywhere, and quiet scrollbars** (asked 2026-12-25, seen on a deck of 12 slides).
  The Files tab, the files panel of a chat and attachments drew PowerPoint and Word with the page's own approximate drawing:
  text overlapped. They now go through LibreOffice like the documents of a chat card (`DocumentPreview`). Panels that set
  `scrollbar-width: thin` showed the system's grey scrollbar; they use the app's thin one, seen only under the pointer.
- [x] **33.19 The agent's browsing stays on screen** (asked 2026-12-25, seen in a trial: the panel was gone while the agent
  browsed). A turn that made its task list as it started browsing opened the session's panel over the Browser panel. With
  one column, what the agent does no longer puts the session's panel over the page it is browsing.
- [x] **33.20 Menus are seen over the Browser panel** (asked 2026-12-25). The page is a native view above the window: the
  menu of the permission mode was cut by it. A menu or a list drawn over the view takes it off, as a dialog does.
- [x] **33.21 The limit of model calls is the host's business** (asked 2026-12-25: the instruction to wrap up showed as
  something the person wrote). It is marked as a note of the host, so the page does not draw it. A turn nobody limited goes
  on by itself, with a note the person does not see (`Limits::continuations`, 0 in the library), then wraps up: four
  times, 500 calls in all (the owner, 2026-12-25; twice at first).
- [x] **33.22 A shifted table is not drawn** (found 2026-12-25 in a trial: the model wrote `2,60` as a number in a table of
  the answer, the comma split it into two cells and every column after moved, with nothing said). A table with a row
  longer than its columns shows a notice instead, and the model is told to write decimals with a dot.
- [x] **33.23 Panels are docked and the folder notice closes** (asked 2026-12-26, after the demonstration: a more
  professional, business look). The tasks panel and the side panels are square and reach the title bar, the bottom and
  the edge of the window, maximized too; the session cards stay cards. The terminal has one header row. In a
  conversation the notice about a folder commands cannot run in closes until the app restarts; the project page keeps it.
- [x] **33.24 The session panel does not scroll sideways** (seen by the owner 2026-12-26: cards slid under the
  conversation). A list of long file names was wider than its card. Names are cut, and what happened to a file is a
  coloured dot with the word in its tooltip, in the panel and under a turn.
- [x] **33.25 A short list of files under an answer, and French where English showed** (asked 2026-12-26). A turn that
  touched many files shows three, documents first and working files last, then "N more files", which opens the whole
  list in the session panel. The Environment card and the Projects pages are translated.
- [x] **33.26 The Results card starts closed and remembers** (asked 2026-12-26). Once opened, by its title or by
  "N more files" under an answer, it stays open, restarts included, until the person closes it.
- [x] **33.27 Opening a document in its program is an icon** (asked 2026-12-26: the line over the pages repeated the
  title). The icon of the format sits in the toolbar of the pages, before the layout choice; the file viewer shows the
  same icon.
- [x] **33.28 No scrollbar beside the session cards** (asked 2026-12-26). The conversation scrolls without a bar,
  and the Results card shows 7 files, the rest behind one line.
- [x] **33.29 The Analytics home keeps its panel** (asked 2026-12-26: Analytics did not follow the project as the chat
  does). The panel stays open there and lists the analyses of the project chosen on the page, under its name.
- [x] **33.30 Analytics opens on the project one is in** (bug seen 2026-12-26: from a project, Analytics showed the
  project chosen there before, and "+" then carried it to the chat). The panel lists the analyses of that project only
  (all of them with none chosen): 33.3f listed every project's.
- [ ] **33.4 The Data page**: tables, import, preview, columns (type, missing, meaning, mask), data memory, quality profile, visibility level.
- [ ] **33.5 The visibility levels and the data permission card**: open / on request, the card, "always allow in this project", the cloud notice.
- [ ] **33.6 The Reports editor**: document with embedded charts and tables linked to results; export through the skills.
- [ ] **33.7 One app**: remove the edition flag and the Analytics installer, keep what is general (automatic skills, system programs, engine).
- [ ] **33.8 Library and Dashboard** (later).

## 3. Journal

- 2026-12-21: phase opened from the owner's decisions after the rehearsal and the reading of Data Formulator; only 33.1 is detailed.
- 2026-12-21: 33.1 done, redesigned after a look in the window (owner: start an analysis inside a project, like a normal session; the rail entry stays as a shortcut).
- 2026-12-23: 33.3c done (dashboard engine and panel); the owner checked the charts in their tiles.
- 2026-12-24: 33.11 to 33.17 validated by the owner after trying the dashboard. Not yet tried by hand: adding, renaming
  and removing a page, moving a tile to another page, dragging from the dock onto the page, the dark page.

## Quality rule and decisions of 2026-12-23

**The owner's rule, for every part from now on:** no easy way out when it is not good for us. A part starts by studying exactly how the
reference projects do it (their code, and the running application where possible), says what we aim for and how fast it must be, and is
built to at least their quality, preferably better. A first version is a step: what is still missing is listed here, and only the owner
drops it. Code is never copied from an AGPL project.

**Decided** (study: `reflexion/14`, outside this repository): take ideas from Apache Superset without integrating it; presentations get our
own React editor over PPT Master's SVG round trip (every export keeps native charts and tables), as a place in Studio like Analytics;
first a chart that can be edited by hand and the Data page, the editor after the demonstration; ECharts for charts later;
database connectors stay postponed.

**Charts (2026-12-23, the owner):** all the chart types are wanted, not a selection: everything Apache Superset, Flint and Data Formulator
draw (about 65, maps included, Benin first). Study: `reflexion/15`. Each is done only when drawn on test data, editable by hand and seen on screen.
Decided the same day: Flint with ECharts is the base for charts; the work starts later.

## Rehearsal of 2026-12-23 (synthetic data, DeepSeek cloud)

Passed end to end: folder linked, data described (named columns masked), dashboard proposed (9 tiles), presentation opened, Word report written. To fix:

- [x] 33.9a Report charts ignore the result's own chart: the compliance chart drew the number of checks (all equal) instead of the rate, and the monthly line came out as bars (`reports.py`, `draw_chart`). Done 2026-12-23: a result that carries a chart is drawn as that chart (kind, x, y).
- [x] 33.9b Three permission cards in one walk (remember, dashboard, create_report); the card's reason line is in English.
  Design (2026-12-23, the owner: these three stop asking): an MCP server's settings may list tools that run without asking
  (`allowed_tools`, host); a deny rule, a danger and the read-only and plan modes still hold. Studio lists those three for its own
  engine only. The engine keeps saying they write (no false read-only claim).
  Done 2026-12-23 (host test with a real stdio server; shell test for the settings); the reason line is said in French and English.
- [x] 33.9c "Propose a dashboard" shows nothing in the panel while the agent works or waits; the card was out of view in the chat.
  Done 2026-12-23: the panel says the agent is working, and a message just sent is scrolled into view. In the replay the
  panel line was seen; the scroll was not confirmed (the window was covered and had stopped redrawing).
- [x] 33.9d Presentation of a tall board (13 rows): figures cut in half, charts overflow their tiles (row height too small; CSS zoom against measured widths).
  Done 2026-12-23: rows never under 64 px (the board is magnified less when tall), charts measured in layout pixels. Seen in the
  replay: a 10-tile board fits one screen, figures whole, charts inside their tiles.
- [x] 33.9e Report layout: a mostly empty first page and a landscape page for one row; raw column names; decimal point instead of comma. Done 2026-12-23: one row of figures reads downwards, headings in words, decimal comma; accents missing in a column name stay as the query wrote them.
- [x] 33.9f The frozen installer (2026-12-21) predates the dashboard: build a new one and walk it once.
  Built 2026-12-24: the Studio installer (Analytics as its page, the version replayed), not the phase 32 edition, whose model
  sees only the shape of the data. `apps/seshat-studio/release/demo/Seshat Studio Setup 0.0.1.exe`, unsigned. Walked: its unpacked
  copy started on empty data, made the engine environment and seeded the engine. Not walked: the installation itself (it would
  replace the installed Studio) and the four steps on this copy.
Replayed 2026-12-23 with the rebuilt app, on the same synthetic folder: description, proposed dashboard, presentation and
Word report passed with no permission card. Still cosmetic: month labels crowd the small line chart of the dashboard panel,
and some column names of the report's quality tables lack accents (they come from the queries).

Seen, lower priority: the model's reasoning shows in English; an analysis composer still says "Seshat Studio" and shows Execute / Workflow.
