# Phase 32 — Analytics: data analysis as a Studio edition

Status: **begun 2026-12-19**. Asked by the owner: ask
questions in French about CSV and Excel files and get tables, charts, and Word or PowerPoint reports, without the data
leaving the machine unless the person allows it. The study is in `reflexion/11-seshat-analytics-phase0.md` and
`reflexion/12-seshat-analytics-spike-jour1.md` (outside this repository). One step at a time (`AGENTS.md`).

## 1. Decisions (by the owner, 2026-12-18/19)

1. The work stays in this repository and in Studio: no copy of Studio, no separate app before the demonstration. The new code is
   kept apart (`apps/seshat-studio/src/renderer/analytics/`, `sidecars/analytics-engine/`) so that it can be extracted later.
2. The data engine is a Python MCP server (DuckDB, pandas, openpyxl, SciPy) that holds **no model call**: tools only.
3. The plan B (Studio, the MCP server, an analyst skill) is built first and must work alone; the interface improves around it.
4. Raw results are kept **outside the project**, in the data folder, kept out of reach of the file tools and commands
   (`deny_read`), and served to the page by a read-only host route. The project holds only what has no cell in it (manifest,
   audit log, aggregated exports).
5. Documents come from skills (PPT Master; Word and PDF skills to be tried), not from a new engine of ours.
6. Extend our own charts; no new charting library (Flint was weighed and left).
7. Tests use synthetic data only. Cloud storage of data is out of the prototype.

## 2. Steps

- [x] **A1 The engine** (2026-12-19; `sidecars/analytics-engine`, 19 tests, driven through the host by `tests/e2e_host.py`). `sidecars/analytics-engine`: import CSV and XLSX (several files), `describe`, `profile`, `query` (read-only
  DuckDB), `list_results`, a log. *Exit*: tests on a synthetic health dataset with reference answers computed apart.
- [x] **A2 The analyst skill (French)** (2026-12-19). `sidecars/analytics-engine/skills/analyste-donnees/SKILL.md`: the order of work (open,
  import, describe, query, explain), what the model sees and what the person sees, DuckDB tips, rules for data about people (aggregates,
  groups under 5 left out, no claim of anonymity or compliance), honesty. `allowed-tools` names the engine's seven tools. The edition puts
  the folder in the host's `skills` folder on first start (A4/A7). *Exit*: the header and the tool names are checked against the engine;
  every SQL the skill teaches runs on the synthetic data; through the real host the model is offered the skill and its start gives
  the instructions (`e2e_host.py`). *Not done*: a real model following it; needs the owner's key entered in Studio.
- [x] **A3 Raw results out of reach** (2026-12-19). `<data folder>/analytics/` (`Host::analytics_dir`, handed to the engine as
  `ANALYTICS_HOME`) is added to the host's secret places (`secret_files`): the file tools refuse it and `request_permissions`
  cannot grant it, with or without a sandbox, whatever the person's list says. `GET /api/v1/analytics/results/{project}/{result}`
  (token, `no-store`, ids checked) is the page's way in. *Exit*: unit tests on the ids and the refusal; two route tests (token,
  traversal, the session's file route does not reach it); `sidecars/analytics-engine/tests/e2e_host.py` through the real host: the
  model is told no cell, and six attempts of the agent's file tools, the person saying yes to every prompt, are refused.
- [x] **A4 The edition** (2026-12-19). `VITE_SESHAT_EDITION=analytics` builds the page as Seshat Analytics (`lib/edition.ts`: `id`, `name`,
  `agentWork`, `plugins`): the rail loses scheduled tasks, teams, workflows and plugins, the home keeps *Analyze data* and *Work with files*,
  the title bar and window say Seshat Analytics. The shell (`electron/edition.mjs`) reads the edition from the installer's package.json
  (`SESHAT_EDITION` in development) and, once, adds the `analytics` MCP server to the settings and copies the analyst skill into the host's
  `skills` folder (a marker file; a server the person removes stays removed). `electron-builder.analytics.cjs` gives it its own app id,
  name, data folder (`seshat-analytics`), output folder and the engine in its resources (`npm run dist:analytics`). *Exit*: 5 node tests on
  the seeding, the page's 340 tests and the types pass; the window was started as the edition on the owner's trial data. *Not done*: the
  installer itself was not built (needs the staged host); the Python environment of the engine is A7.
- [x] **A5 Charts** (2026-12-19). `BoxPlot`, `ECDF`, `QQPlot`, `ErrorBars` (new, `statcharts.tsx` over `charts/statistics.ts`: quartiles, whiskers at
  1.5 IQR, step ECDF, normal quantiles, Gaussian density); `Histogram` gains density and mean/median marks, `Heatmap` a diverging mode
  around a centre; `Tabs`, `Tab` and `Accordion` were in the catalog but not drawn, they are now. `data("r_3", "col")`, `distinct(...)`,
  `groups(...)` let the model name cells without typing them: the page reads the stored result from the host and rewrites the block before
  parsing (`analytics/dataRefs.ts`, `resolver.ts`; `richblocks/view/dataRefs.ts` is the hook, so the block language knows nothing of
  analytics). A lone column of numbers gets a histogram by itself; a result of more than 50 rows draws 20 (observations, not a table).
  The agent-prompt catalog (`crates/agent-prompt/catalog/rich_ui.json`) was regenerated with `npm run ui-catalog` and one line added to
  `shape_charts.md`; the skill has a chart table. *Exit*: 354 page tests (statistics, references, parsing of every new call, the generated
  histogram), `ui-catalog --check`, 33 agent-prompt tests; with DeepSeek in the real window the model wrote a box plot of the cost by
  department and an ECDF from references, drawn from the host's cells, and commented them. *Not seen*: `QQPlot`, `ErrorBars`, diverging
  heat map and the tabs drawn in the window (tested as parsing only).
- [x] **A6 Reports** (2026-12-19, engine side done). Finding that changes the plan: a document needs the cells, which live out of the
  agent's reach (and in `shape` mode the model never saw them), so a skill's script cannot build it; and Anthropic's `docx` skill assumes
  its own sandbox (`docx` for Node preinstalled, `pandoc`, `pdftoppm`, `zip`), none of which a Windows demo machine has offline. So the
  engine gets a tool `create_report(project, title, format, sections[{heading, text, result, chart, table, caption}])`: the model gives
  the words and the ids of results, the engine puts tables and charts (matplotlib) in a Word, PowerPoint (python-pptx), Excel or PDF
  (Word through LibreOffice, when installed) file in `<project>/rapports/`, and tells the model a path and counts, nothing of the content.
  The skill teaches it. *Exit*: three tests (every format, counts only in the answer, refusal of a bad id or format, chart choice by
  shape), a Word report and a deck rendered and looked at; Word 0.6 s, PowerPoint 1.1 s, PDF about 8 s. *Not done*: PPT Master (58 MB,
  MIT, a long model-driven workflow) for polished decks, not tried; a real model asking for a report in the window; the files in
  `rapports/` are readable by the agent (in `shape` mode it could open them: the skill says not to; a host rule would close it).
  *Window trial, 2026-12-19*: DeepSeek built a Word report through `create_report` (2 charts, 3 tables, 5 pages, read and looked at: clean).
  The chat card of the file was not clickable: `present_artifact` refuses a file outside the conversation's folder, and the trial task has no
  folder (with the project folder chosen in the composer the file is found). A card for a Word, PowerPoint, Excel or PDF file had no click at all, whatever the folder: it now opens the chat's own viewer in the right panel (seen in the window). *Defaults at start*: `electron/defaultSkills.mjs`
  downloads `ppt-master` and the new catalog entry `anthropic-skills` (docx, pdf; Apache-2.0, pinned at `c82f95b`) in the background when
  missing and makes their environments; a failure waits for the next start. Seen in the window: both ready after about 8 minutes on a slow line.
  *PPT Master in the window, 2026-12-19*: DeepSeek made a 4-slide deck (title, context, distribution with a native table and a native chart,
  limits) in `rapports/`; rendered and looked at: polished (own palette, headline figure, amber highlight on the two leading departments).
  Cost: about 15 minutes in all with a power cut in the middle (the run resumed from the project folder's state), over 20 steps, a long
  model-driven workflow. Two things for the demo: it stops on a design-confirmation page it serves at `127.0.0.1:5050`, which the app does
  not show (the person has to open it: to wire into the conversation), and it is slow, so a quick deck is better made by `create_report`
  (pptx, 1 s) and PPT Master kept for the polished one. Its numbers come from the model's own text, not from the stored results: in
  `shape` mode it cannot have them, so PPT Master is for `rows` mode or synthetic data only.
  *Faithful preview, 2026-12-19*: the in-app drawing of a Word or PowerPoint file (`pptx-preview`) distorted PPT Master's deck (broken chart,
  overlapping text) though PowerPoint shows it well. Now the shell turns the file into a PDF with LibreOffice (`electron/pdfPreview.mjs`, bytes in,
  cached by hash, own LibreOffice profile, one conversion for two simultaneous asks) and the panel draws it with the PDF viewer, with an "Open in
  the app" button; without LibreOffice (or on failure) the old drawing stays, marked approximate. Seen in the window: the deck is exact, about
  12 s the first time. LibreOffice must be on the demo machine (A7).
  *PPT Master's confirmation page*: a finished command that launches `confirm_ui` and printed a 127.0.0.1 address now opens that page in the app's
  browser panel, once per call (`announcedLocalPages`, 2 parse tests). Checked by the owner in the window on 2026-12-19: it opens.
  *Before the demonstration (2026-12-19)*: a wide table (more than 6 columns) of a Word report gets a landscape page and smaller type; the
  analysis steps, result notes and the new `create_report` step speak the page's language (fr/en, tested); Settings > Data controls has, in
  the Analytics edition only, a switch "the model sees the values of results" that rewrites the engine server's `--privacy` and reloads the
  servers (`analytics/privacyMode.ts`, 2 tests; the card itself not yet seen in a window).
  *Demonstration model (owner, 2026-12-20)*: DeepSeek in the cloud, on synthetic data only; the privacy switch stays on the shape-only mode by default.
  *Titles model without asking* (owner, 2026-12-20): after llama.cpp the shell downloads the small titles model (`ensureTitlesModel`, 4 tests) unless
  titles are off; the page's offer card no longer shows while an install or that download is running (it stays the fallback when they failed).
  *PPT Master "never installs" (owner, 2026-12-20)*: not the environment. The task log of the window shows `skill.clone ppt-master failed`:
  on a slow line (30 KB/s) the server closed the connection half way (`schannel ... missing close_notify`, `early EOF`), git keeps nothing and
  cannot resume, so the repository went back to "not installed". The host (`skill_repos.rs`) now tries git 3 times from nothing, then GitHub's
  archive, before the task fails (compiled; not reproduced against a cut line). That window was also started with `SESHAT_NO_DEFAULT_SKILLS=1`
  by me, so it did not install the default skills by itself; the real app does.
  *Name and language of the edition (2026-12-20)*: the texts that named "Seshat Studio" (composer placeholder, update notices, setup, About,
  skills page: 42 strings) now say `{{product}}`, filled with the edition's name by the i18n options; the GitHub App texts keep the real
  app name. Seshat Analytics opens in French unless a language was chosen.
- [ ] **A8 (proposal, after the demonstration) An Analytics space in Studio.** The owner's idea: instead of an edition, a second entry in the
  rail with its own icon, sharing everything of the general chat but with a data-specialised system prompt, and a notebook look: the agent's
  SQL, Python and R appear as cells with their output right under, the conclusion stays a chat answer, and the report or deck comes from
  there. Needs: a session kind with its own prompt and the analyst skill on; cell views for the engine's tools; a `run_python` tool in the
  engine whose output goes through the same privacy rule (in `shape` mode the model gets the shape of what a cell printed, not the cells);
  code run in a sandbox (the host's sandbox program), no network. R only if an R is on the machine.
  *Direction noted (2026-12-21), to be clarified before any work*: the rehearsal on the installer showed the limit of adapting the general
  chat (a slide table cut at ten rows, a permission prompt to copy a report, an agent that improvises). The owner's direction: Seshat Studio
  stays the general app with its main agent unchanged, plus what everyone gains (automatic skills and system programs, the data engine, the
  extra generative-UI blocks); Analytics becomes **a place of its own** in Studio, an icon under the "+" of the rail, with **its own
  analytics agent** (a specialised prompt, built and tested for data work), sessions of its own beside the projects' sessions, a
  **notebook look** (cells coloured by language, SQL / Python / R named, output under each cell) and later a workspace per project (dashboard,
  data). The open-source Microsoft project cloned earlier is to be read first for the interface. Nothing is decided on design or behaviour
  yet: the next step is that reading, then a design written here for the owner to decide. The Analytics edition and its installer stay as
  they are for the demonstration; the edition flag is to be reviewed when the design is chosen.
  *Demonstration build frozen (2026-12-21)*: commits up to `73863c8` (privacy switch, French default and product name, titles model, the
  folder asked first by "Analyze data", LibreOffice warm-up at start so the first preview is quick, slide tables up to 16 rows); installer
  `release-analytics/Seshat Analytics Setup 0.0.1.exe` (242 MB, built 2026-12-21 13:41, unsigned). Rehearsal done on the unpacked app with
  DeepSeek cloud on synthetic data: chart, Word report (wide table on a landscape page), PowerPoint deck. Not yet seen in a window: the
  privacy switch and the Models page after the layout fix.
  *Rebuilt with the welcome fixes (2026-12-21)*: the Analytics welcome and setup screens name the edition (they showed the Seshat Studio
  wordmark) and their three step labels are translated. Studio's installer was built from commit `037c80e` and Analytics's again from `c616daa` (its own welcome tagline): `release/Seshat Studio Setup 0.0.1.exe`
  (215 MB, the host only, 14:26) and `release-analytics/Seshat Analytics Setup 0.0.1.exe` (231 MB, host, engine and uv, 14:47); neither is
  signed. They are two installed apps from one source tree (`dev.seshat.studio` and `dev.seshat.analytics`, each with its own data folder, keys
  and conversations, installable side by side); nothing is shared between them at run time. *The Analytics installer is temporary*: it is the
  demonstration build. With the direction above (Analytics inside Studio, so a project can hold both conversations and analyses) there will be
  a single installer, and the edition flag and `electron-builder.analytics.cjs` go away when that lands. The real-browser offer at first start
  stays in Analytics: the app is Studio with Analytics inside, so the offer is legitimate. Checked on the installed Analytics (silent setup in
  `D:\tmp`, throwaway data, removed after): the privacy switch writes `--privacy rows` and back, and the Models page fits the window.
- [x] **A7 The demonstration machine** (2026-12-19).
  *Engine environment*: `electron/analyticsEnv.mjs` makes `<data>/analytics-env` with `uv` (staged into the installer by `scripts/stage-uv.mjs`,
  `uv-bin/` -> `resources/uv`) from the engine's pyproject (duckdb, pandas, numpy, openpyxl, scipy, matplotlib, python-docx, python-pptx; 307 MB),
  in the background at the first start, then asks the host to reload its servers so the engine starts without a restart; a marker holds the
  pyproject's fingerprint (a new engine renews it), a failure is a notification and a retry at the next start. The MCP entry now always points at
  that environment's Python (never the system's). Real run on this machine: made in 2 s (uv cache), all 28 engine tests pass in it.
  *Privacy checks, run again through the real host*: `e2e_host.py` passes with the 8 tools (the model is told no cell; the file tools,
  the person saying yes, are refused six times; the route needs the token). No updater, analytics or telemetry in the shell. *Known limit*: a
  report in `<project>/rapports/` holds cells, and the agent's file tools can read it in `shape` mode (the skill says not to; only a host rule
  would close it): for confidential data use the local model, or no report request.
  *Installer built*: release host (3 min 39 s) staged, `node scripts/dist-analytics.mjs dist` gives `release-analytics/Seshat Analytics Setup
  0.0.1.exe` (242 MB, unsigned: Windows will warn). The unpacked app was run from a throwaway data folder: at the first start it made the
  environment with its own uv, reloaded the host, and the engine ran from the app's resources on that environment (process seen). *Not done*:
  nothing was tried on a second computer, no offline first start (needs the internet once), the first-start
  progress is only a log line and a notification on failure.
  *Installed for real, 2026-12-19*: the setup run silently into `C:\seshat-analytics-dev\installed` and started with no test variable: in about
  3.5 minutes on this line it made the environment, reloaded the host (the engine process runs from the app's resources on that environment),
  downloaded PPT Master and the Word/PDF skills with their environments, and had the analyst skill in its own data folder
  (`%APPDATA%\seshat-analytics`, apart from Studio's). The window itself was not looked at in this run.
  *Install without asking* (owner's rule: what the app needs and does not find, it installs, no question): at every start the shell now also
  installs llama.cpp when the host finds none (`ensureLlamaCpp`, the build recommended for the machine), after the default skills. Seen in the
  unpacked app on a throwaway data folder: CUDA build, about 10 minutes on this line, 1.4 GB on disk, then `ready`. Models stay the person's
  choice (they are large). LibreOffice and Node.js (system programs): `electron/systemPrograms.mjs` installs a missing one with `winget`
  (silent, agreements accepted) before the default skills; Windows shows its administrator prompt once. Checked here only as "both found"
  (4 tests with a fake winget); a real install was not run because both are already on this machine. Other systems: logged, not installed.
  *Reinstalled and checked, 2026-12-19*: the rebuilt setup run silently over the old install on empty data: LibreOffice and Node.js found,
  engine environment made, PPT Master ready, llama.cpp (CUDA) installed. One failure seen once: `anthropic-skills` ended with a 400 on its plan
  and its folders were absent although its tasks said succeeded; cause not found; a second start with the skill folders removed made both
  repositories fine. A default repository that fails is now tried once more at once (test). The setup on disk predates that retry.
  *Machine prerequisites* (to do before Saturday): the first start needs the internet once (uv fetches a Python 3.12 and the packages, then it
  runs offline; PPT Master and the Word/PDF skills download at the same start); LibreOffice for the faithful preview and the PDF; Node.js for the
  Word skill's scripts; a model key (DeepSeek for synthetic data) or a local model.


## 3. Journal

- 2026-12-19: phase opened; the spike (a stdlib MCP server, a local result file read by a tool view, a rich block fed without the
  model) showed the chain works; the agent loop drops `ToolOutput.structured` (not used here).
- 2026-12-19: A3 done. The file tools were already refused by the host's secret places, which the permission guard still
  turns into a question to the person first; a yes does not open it (the tool then refuses). Listing is hidden as well as
  reading: the agent learns the names of results from the engine's `list_results`, not from `list_dir`. In a project folder the
  sandbox's commands on Windows are not confined to a list (ADR 0020): a command reads the folder unless it is named, and it is
  named here by the same list. Not tried: a shell command against the folder (needs the sandbox program, not in this run).
- 2026-12-19: the page side of A3 done: `renderer/analytics/` (a pure `resultToDsl`, `AnalyticsResultView`, one line in `toolDisplay`) draws
  the result of `mcp__analytics__query` as a table and a bar chart from the host route. Seen in the page against the real host and a
  scripted model: the departments, drawn from cells the model never received. Found: the engine read the host's UTF-8 as Windows-1252
  (a title or an accent in a SQL literal came out garbled): fixed with a test that fails without the fix. Open: the result sits inside
  the folded steps of the turn; it should come out of them (decision for the owner).
- 2026-12-19: the result now comes out of the folded steps: `MessageItem` draws the turn's analytics queries (`analyticsQueries`) in the answer,
  above the steps, and the step itself only says where it went. Numbers in rich tables and metrics follow the app's language
  (`localeNumber`: `1 645` in French) instead of the system's. Seen in the page against the real host, in English and in French.
- 2026-12-19: A2 written and checked offline. What a model does with it is unknown until a real-model run (the scripted one only plays a
  fixed script).
- 2026-12-19: A4 done. A real run with DeepSeek showed the analyst skill works; the steps of the engine are one chat family with a line each.
- 2026-12-19: A5 done. A result of one row per observation drew a 200-row table in the answer; a result over 50 rows now draws 20.
- 2026-12-19: A6 engine side done; the engine, not a skill, builds the documents.
