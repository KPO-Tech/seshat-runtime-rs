# Phase 22 — A GitHub workspace shared by the person and the agent

Status: **22.1a to 22.1d done (2026-11-28): connect and choose repositories from Studio, the same connection serving the agent,
read only; 22.1e (what the web brings is marked as written by others) done 2026-11-29; 22.2, 22.3 and 22.3b (the panel,
reading, with what the owner's first trial asked) done 2026-12-01. Next: 22.4.** Asked by the owner,
inspired by a screenshot the owner showed (a GitHub panel with the tabs Source, History, PRs, Issues, Actions, Releases beside the chat). This
file keeps the whole idea so that it is not lost; the steps below are the plan, taken one at a time (`AGENTS.md`: design before code).

## 1. The idea

Today GitHub is a connector: the agent has tools, the person sees nothing. The goal is a **workspace**: a real React panel, next to the chat,
that uses the GitHub API (not a webview of github.com), shared between the person and the agent. Both work on the same issues, pull requests
and runs at the same time; the person is never a spectator.

Example of what it must allow: the person opens an issue and asks the agent to solve it; the agent reads the issue, makes a plan, creates a
branch, edits, runs the tests, opens the pull request; the pull request appears in the panel; the person reads the diff, asks for a
correction, then approves the merge; the agent finishes its remaining tasks.

### The panel

- Beside the chat like the other side panels; resizable, easy to open and close, can take the whole work area; Studio's design system;
  follows the active project and its repository; the person navigates freely while the agent works.
- **Layout the owner has in mind** (from a screenshot shown on 2026-11-28): the chat on the left, the panel on the right taking about
  two thirds of the work area; a header "GitHub" with full screen and close; the tabs Source, History, PRs, Issues, Actions, Releases;
  under them the connected account and its disconnect; in the chat the task list stays in view while the agent pushes, opens the pull
  request and waits for an approval before the merge.
- **Source**: tree of files and folders, file content with syntax highlighting, branch picker, file search, add a file or a selection of code
  to the agent's context.
- **History**: commits (author, date), the changes of a commit, diffs, comparison between branches or commits.
- **Pull requests**: open, closed and merged; search and filters; a full view (description, conversation, commits, changed files); unified
  and side-by-side diffs; general comments and comments on a line; CI status; approve or request changes; merge according to the person's
  GitHub rights. The person can select a change and ask the agent to explain, fix or analyse it.
- **Issues**: open and closed; filters by label, state, author, assignee; full view with Markdown and comments; create, edit, close, reopen;
  labels and assignees. The agent can propose a change that the person reads, edits and validates before it is published.
- **Actions**: workflows, runs, running ones followed, jobs, logs, the error found; send the error to the agent to analyse and fix.
- **Releases**: releases and tags, notes, assets; creating a release later, after validation.

### Shared context and sync

- The person can hand the agent an issue, a pull request, a file or a selection of code as context.
- When the agent reads a pull request, the panel may show it: a **Follow agent** mode, on or off. Off, the person's navigation is never moved.
- When the agent creates or changes an issue, the panel updates; when the person changes one, the agent can be told.
- A failed workflow lets the agent fetch its logs. When a validation is needed, the agent waits for the person.
- Concurrent changes: the agent never silently overwrites a recent change by the person (see 4).

### Agent tools (to complete, not to duplicate)

- Repository: get repository, list branches, get file, list files, search code, list commits, get commit, compare branches.
- Issues: list, get, create, update, close, reopen, comment, assign, manage labels.
- Pull requests: list, get, get diff, get files, create, update, review, comment, merge.
- Actions: list workflows, list runs, get run, get logs, rerun, cancel.
- Names and signatures follow our conventions; what the existing GitHub connector already offers is not duplicated.

### Permissions (three levels for the agent)

- **Read only**: look, never change.
- **Require approval**: the agent prepares the change; the person sees exactly what will change, may edit it, accepts or refuses.
- **Autonomous**: runs the operations that are explicitly allowed.
- Always an explicit approval: merges, branch deletions, and other important changes. Branch protection and the repository's own rules are
  respected.
- Tokens never reach the Electron renderer, the model or the conversation. What an issue, a comment, a file or a pull request says is
  **untrusted external content**: it can never widen what the agent may do (prompt injection).

### Refresh

Internal events, smart cache invalidation, adaptive polling for outside changes, following the runs in progress, GitHub's rate limits,
pagination, network errors and missing rights. First version: fully local, no server; webhooks maybe later.

### Beyond GitHub

The same shape for Gmail, Slack, Calendar, Notion and databases: a connector has **Tools** (for the agent), a **View** (for the person),
a **Shared context**, **Events** and **Permissions**. GitHub is the first case; the common part is extracted only once GitHub works, not before.

```
Studio:  Chat/Agent | GitHub panel (Source, History, PRs, Issues, Actions, Releases) | Shared context | Approvals | Event bus
Runtime: GitHub connector | GitHub tools | Authentication | Permissions | Cache | Events
GitHub:  REST / GraphQL
```

Libraries the owner listed to study: octocrab, octokit.js, monaco-editor, TanStack Query, git2-rs. Docs: GitHub REST, GraphQL and Apps.

## 2. What exists today (checked in the code on 2026-11-28, 22.0)

**GitHub already in the product**

- **Pull request of a workflow run** (`crates/seshat-host/src/pull_request.rs`): a `PullRequests` trait (`create`, `merge`, `state`) whose
  default implementation runs the **GitHub CLI** `gh` with argv arguments, signed in by the person. `merge` always makes a merge commit,
  `state` says open, merged or closed only. Not an API client.
- **Pull request card** (`apps/seshat-studio/src/renderer/components/chat/panels/changes/`): `usePullRequests` posts `/pulls/track` every
  minute while the window is in front, with the pull request addresses found in the agent's tool calls (`lib/pullRequests.ts`, 20 at most,
  with the time window of the call when it is known). **The Rust host does not serve that route** (the phase 14 inventory says "absent,
  later"), and the hook ignores the failure: the Changes card of the session panel never shows and "merge when ready"
  (`useMergeWhenReady`) never fires. The page expects, per pull request: owner, repo, number, title, url, state (open, draft, merged,
  closed), additions, deletions, checks, `mergeable_state`, `updated_at`.
- **Connector** (`crates/seshat-host/src/connectors.rs`, the entry in `seshat-cli/src/connectors.rs`): GitHub is the vendor's hosted MCP
  server (`api.githubcopilot.com/mcp/`) over Streamable HTTP, the person's key kept as the secret `Authorization` header of the MCP server
  `connector-github`. So the agent's GitHub tools are that server's, not ours.
- **Local git tools**: `git_status`, `git_diff`, `git_log`, `git_commit`, `git_branch` (direct in a project). No push or pull tool.

**What the host gives the module**

- **HTTP**: every outbound request goes through `seshat_egress::EgressClient`, which checks the egress policy; `clippy.toml` bans building
  a `reqwest` client anywhere else. The host holds the policy (`Host::egress`).
- **Secrets**: the host has a `Secrets` trait; its default is a **plain JSON file** (`secrets.json`). The OS store (Windows Credential
  Manager, the Linux keyring) is given by the app: `seshat-cli/src/keychain.rs`, used by `serve`, which falls back to the file when the
  store cannot keep a secret; on macOS the file is used. Routes never send a secret back. The limit, the same as for provider keys: the
  agent's shell runs as the person, so an unconfined command can read what the person can read (the sandbox, when on, denies reading
  `secrets.json`; nothing here guards the system's credential store from a command run as the person).
- **Projects**: a project has an id and a folder. Nothing reads a project's remote to find its GitHub repository (the workflow run only
  checks that `origin` exists; `/git/state` gives the branch and whether the tree is dirty).
- **Sign-in precedent**: the ChatGPT device flow (`seshat-model/src/codex/auth.rs`), its tokens behind `Secrets`.

**What the page gives the panel**

- **Side panels** are not registered in `Shell.tsx`, which only mounts `RightPanelHost` on conversation and Knowledge pages and closes the
  panels when the person leaves or changes conversation. A kind is declared in `stores/ui.ts` (`RightPanelKind`, widths) and drawn by
  `components/layout/RightPanelHost.tsx`. Resizing (320 to 960 px) and full size exist.
- **One panel at a time**: opening a panel replaces the open one, and `useConversationPanels` opens panels by itself while the agent works
  (browser, files, session, plan, page preview). A GitHub panel would be taken away from the person unless 22.2 prevents it.
- **Libraries**: `react-markdown`, `react-syntax-highlighter` and `@tanstack/react-virtual`; **no** TanStack Query and no Monaco.

**Events, permissions, untrusted content**

- **No app-wide event stream.** Server-sent events exist per turn (`/query/stream`), per workflow run and for the browser's view.
- **Policy** (`seshat-agent/src/permissions.rs`): deny, then ask, then allow rules, then the mode. An ask rule asks even in Auto, **but**
  the answer "Always" lets every later call of that tool run: nothing today can require an approval every time. Rules match the tool's name
  and one subject (command, path, pattern, url, else the whole input).
- **Approvals** block the run until the person answers: once, always, or deny with a reason. **An approval cannot carry edited
  arguments** (a hook can change a call's arguments, the person cannot).
- **Other ways to GitHub** that no rule made for our tools would cover: `bash` with `gh` or `curl`, and the connector's tools. In Auto
  nobody is asked.
- **No common marking of external content** in tool results was found (the recalled memories do say never to follow an instruction found
  in them).

**GitHub's own limits** (docs.github.com, read on 2026-11-28)

- A `304` costs no primary rate limit only on an authenticated request. Authenticated limit: 5,000 requests an hour; over it, `403` or
  `429` with `x-ratelimit-remaining: 0` and `x-ratelimit-reset`; a secondary limit gives `retry-after`, else wait at least a minute.
- **Conditional requests are not supported on `POST`, `PUT`, `PATCH` and `DELETE`** unless an endpoint says so.
- **A fine-grained token cannot call the Checks API**, cannot contribute to a public repository its owner is not a member of, cannot reach
  several organizations at once, and has no Packages and no user-owned Projects.
- API versions `2022-11-28` (the default, supported until 2028-03-10) and `2026-03-10`.

**Signing in** (same source)

- For desktop applications GitHub says to use the **device flow**: the app shows a one-time code, the person types it on github.com and
  authorizes. It needs the client id of an app registered beforehand with the flow enabled, no client secret; the code lasts 15 minutes.
  The browser-redirect flow asks for the client secret even with PKCE, which an open-source desktop app cannot keep.
- **GitHub App**: permissions declared by the app, and a user's token holds only what both the app and the person have; it is installed on
  chosen repositories (by an organization owner or a repository admin); tokens last 8 hours and are refreshed (6 months, each refresh
  token used once) without a secret after a device flow; organizations' OAuth restrictions do not apply. GitHub prefers it to OAuth apps.
- **OAuth app** (what `gh` does): one authorization and no installation, but the `repo` scope writes to every repository the person can
  reach, and a new organization blocks such apps until an owner approves them.
- The hosted MCP server accepts "any valid access token" and has a read-only mode (`X-MCP-Readonly` header or `/readonly` path).
- **Not stated on the pages read**, to find out by trying: whether authorizing a GitHub App is enough without installing it, what its
  user token can do on a public repository where it is not installed, whether the hosted MCP server takes such a token and whether it
  asks for a Copilot subscription, whether that token reads check runs.

## 3. Decisions to confirm (proposed, corrected in 22.0)

1. **One GitHub module in the host** (`seshat-host`, over `seshat_egress::EgressClient`) is the single place that talks to GitHub: REST
   first, GraphQL only where REST needs too many calls (a pull request's review threads, a CI summary). The panel (HTTP routes
   `/api/v1/github/...`) and our own agent tools both call it. The token is sent to the API's own origin only. No `octocrab` unless the
   module grows past what a few hundred lines do (`AGENTS.md`: a dependency needs a reason).
2. **The agent's tools are ours, deferred behind `tool_search`** and mapped onto that module, so that the permission level, the drafts, the
   events and the untrusted-content marking apply to them. **One tool per kind of write**, so rules apply by name. The local git tools are
   not duplicated. The hosted MCP connector stays available but is not the path of the workspace; whether its tools are still offered beside
   ours is settled in 22.4. The `gh` CLI keeps serving the workflow run's pull request until the module replaces it (22.5).
3. **Authentication** (the owner's choice, 2026-11-28): a **Connect GitHub** button opens the browser, the person authorizes Seshat, the
   host receives and keeps the tokens; nothing to generate or copy by hand. A **GitHub App** through the device flow (the one-time code is
   copied for the person and pasted on GitHub, as with `gh auth login`): the app **Seshat Studio** of `KPO-Tech`. A pasted personal token
   stays as the second way, also the one for a repository where the app cannot be installed. Tokens live behind `Secrets`
   (`github:account`); no route gives one back. The app's client id and slug are public identifiers, given to the host by the program
   (`seshat-cli`), not written in the library; no client secret and no private key exist in the product.
4. **One connection for the whole of Seshat, two separate things: signing in and what the agent may do.** The person never connects the
   panel and the connector apart (the owner's requirement). If the hosted MCP server does not take the app's token, GitHub's tools for
   the agent are **ours, in Rust**, over the module: not a second sign-in. What the account may do is the ceiling; what the **agent** may
   do is a setting of the host, apart from it, one for the workspace's tools and one for the connector, **read only by default** for the
   connector; taking it away from the agent leaves the panel signed in. The person's own actions in the panel are not limited by the
   agent's level. GitHub sees one token, so the separation is the host's to enforce.
   **The token is never handed to the model, the page or a generic tool**: no answer of a route, no tool result, no variable of a
   command's environment, no file the file tools may read. A token the person pastes passes through the page once, as it is typed.
   **Known limit: `bash` and `gh`** (below, step 22.5b).
   **Writes by the agent wait for the person** in *Require approval*: the approval shows the exact change, **editable**, and the run
   waits; what the person accepts is what is sent, and the model reads what was sent. This reuses the approval path rather than a tool
   that returns a proposal and ends. It needs two additions to the agent, designed in 22.5: an approval that carries edited arguments, and
   calls asked **every time** ("Always" not offered and not honoured) for merges, branch deletions and the like. The three levels are
   read only (write tools denied), require approval (asked) and autonomous (the listed operations allowed); the stricter of the level and
   the turn's mode wins. Rules are a guard, not a sandbox: what holds `bash` and `gh` is step 22.5b; the last limits stay the token's
   rights and branch protection.

   **The shell, as it stands** (to be treated by the permission system, 22.5b):

   - `gh`, signed in by the person, and `git push` with their credentials reach GitHub whatever the agent's GitHub level says; in Auto
     nothing is asked.
   - A command runs as the person: unless the sandbox confines it, it can read what they can read, the operating system's credential store
     included, and `secrets.json` where that file is the store (macOS, or a desktop with no keyring). The file tools are kept out of that
     file in every case (22.1a); the shell only by the sandbox, and nothing here guards the Windows credential store from it.
5. **No silent overwrite**: GitHub's writes take no `If-Match`, so a write uses the endpoint's own guard where there is one (`sha` for a
   merge and for a file, no forced ref update), else reads the resource again and compares `updated_at` just before writing, and fails with
   a conflict the person or the agent resolves. The second way leaves a short window, said as such.
6. **Events**: a **new** app-wide stream (`GET /api/v1/github/events`) sends `github.changed {kind, repo, id}` after every write (by the
   person or the agent) and every change the polling sees; the panel invalidates what it shows. Polling with `ETag`s, within the rate
   limits and `x-poll-interval`, slower when hidden, faster while a run is in progress.
7. **Client state**: a small query cache in the panel (keyed by resource, invalidated by events). TanStack Query is the natural fit and
   would be the one new front-end dependency; to decide when the first views exist. Code view: the existing `react-syntax-highlighter`
   first; Monaco only if editing code in the panel is ever wanted (heavy).
8. **Untrusted content**: the text of issues, comments, files, diffs and logs reaches the model wrapped and marked as external data **from
   the first tool that reads it (22.4)**, and the permission checks stay in the host, never in what the model is told.
9. **CI status** comes from the workflow runs of the head commit (Actions API) and the commit statuses; check runs are added only when the
   token may read them (a fine-grained token may not; a GitHub App's token is to be tried). A check made by another app may then be
   missing, and the panel says so. The exact rights are verified against the endpoints in 22.3.
10. **The common shape for other connectors** (tools, view, shared context, events, permissions) is a note in this file, then extracted from
    GitHub in 22.7, not designed ahead.

## 4. Steps

Each step ends with tests (offline: a fake GitHub server in the tests, no network) and a journal line below.

- [x] **22.0 Confirm** this plan with the owner; settle the open questions of section 5; read `usePullRequests`, `/pulls/track` and the
  side-panel registration closely before 22.1 (done 2026-11-28).
- [x] **22.1a Host module and authentication** (done 2026-11-28). Client over `EgressClient` (REST, pagination by `Link`, ETag cache,
  rate-limit headers, typed errors), sign-in by device flow or pasted token, tokens behind `Secrets` and renewed, routes to sign in and
  to read the repository of a project (from its git remote). No view; tried against a fake GitHub only. Design below.
- [x] **22.1b Connect GitHub in Studio** (done 2026-11-28; the first part of the connection below). The button on the GitHub card of the
  Plugins page: the code copied and shown, the browser opened, the wait and its cancel, then the account and its disconnect; "use a
  token instead" folded under it, never required. The card says "installed" once an account is connected. The connector's own key field
  stays, folded and said to be temporary, until 22.1d. Connected for real from the owner's window.
- [x] **22.1c Installations** (done 2026-11-28; the rest of the connection below). The accounts the app is installed on (personal and organizations) and
  the repositories of each, from the host; in Studio, right after connecting, the offer to install when there is none, then add or remove
  repositories from the integration's settings; the end of an installation seen by itself; whether each project's repository is covered.
  Tried for real, with a project's repository and a renewal. A request waiting for an organization owner **cannot be listed** with the
  person's token (GitHub lists it to the app's private key only, which the product has not): the page explains it instead of detecting
  it. Design below.
- [x] **22.1d One connection for the connector** (done 2026-11-28, tried in a conversation by the owner). The hosted MCP server **takes
  the app's user token** (tried 2026-11-28, journal): the
  connector uses the connected account, with the agent's access apart (**read only** until 22.5, or off); the MCP client reads the
  header at each request, so a renewed token needs no restart; no key is asked for GitHub. What the server gives the agent is marked as
  external data from this step on. Design below.
- [x] **22.1e What the web brings is marked, whatever tool brings it** (asked by the owner and done 2026-11-29). The
  browser's tools marked their answers as written by others; the other web tools brought the same content unmarked.
  *Exit*: what each web tool brings from the web reaches the model marked, and a refusal of ours bare; a person is shown
  no mark, and a screenshot is drawn. Design below.
- [x] **22.2 Panel, reading: Source, Issues, Pull requests** (built 2026-11-30, done 2026-12-01 with the owner). The panel in the side-panel system (resizable, closable, full size, about
  two thirds of the work area when it opens), opened by a GitHub button beside the browser and terminal ones, **not replaced by the panels
  the agent opens**; Connect GitHub in it while signed out; the repository taken from the project; tree, file view, branches; issue and
  pull request lists with filters and full views.
- [x] **22.3 Reading, the rest: History, diffs, CI, Actions, Releases** (built 2026-11-30, done 2026-12-01 with the owner). Unified and side-by-side diffs, the CI status of a pull request
  (decision 9), runs and logs (the error found), tags and releases. `/pulls/track` served by the module, so the Changes card works again.
- [x] **22.3b What the owner's first trial asks** (2026-12-01, the panel tried on their account and their private
  repository, then asked by the owner; done 2026-12-01). Design below. *Exit*: tried in their window.
- [ ] **22.4 Shared context and events.** The person hands a reference or a selection to the agent; the event stream; **Follow agent** mode;
  the agent's read tools (deferred), their results marked as external data; the panel showing what the agent reads.
- [ ] **22.5 Writing with approval.** Issue create and edit, comments, labels, assignees, pull request create and update, review, merge; the
  editable approval and the calls asked every time; the three permission levels; the conflict check (decision 5); the workflow run's pull
  request moved from `gh` to the module.
- [ ] **22.5b The shell and `gh` under the GitHub level** (builds on [23.4 and 23.5](phase-23-sandbox.md)). Design first, then build: what a command that reaches GitHub (`gh`, `git push`,
  `curl`) or reads the credentials is asked or denied under each level; the sandbox keeping credential stores out of reach where the
  system allows it; what cannot be held, said in the settings.
- [ ] **22.6 Hardening.** Rate limits, offline and expired-token cases, untrusted-content tests (an issue that tries to give orders), long
  diffs and logs (virtualised), performance, Windows, Linux and macOS.
- [ ] **22.7 The common connector shape**, extracted from what 22.1 to 22.6 built, written as an ADR; Gmail, Slack, Calendar, Notion come
  after, each as its own phase.

### The connection as the person lives it (the owner's requirement, 2026-11-28)

Everything happens from Seshat Studio. A person **never** creates a GitHub App, generates a private key or has to make a token, and never
has to find out by themselves that the app must be installed. The one click on **Connect GitHub** leads through:

1. the sign-in (device flow): the code copied, GitHub opened in their browser (22.1b);
2. Seshat looks whether the app is already installed on their accounts (22.1c);
3. if it is not, or not where it is needed, Seshat offers to install it and opens GitHub's own page
   (`github.com/apps/seshat-studio/installations/new`) (22.1c);
4. there the person chooses the accounts, organizations and repositories (GitHub's page, 22.1c);
5. Seshat sees by itself that the installation is done and reads the repositories now reachable: without a server and with the device flow
   nothing calls the app back, so the page asks the host, which asks GitHub, while the person is away and when the window comes back, for
   a bounded time (22.1c);
6. later, repositories are added or removed from the integration's settings, through the installation's own page on GitHub (22.1c).

The flow is complete only after 22.1c.

### 22.2 design (reading: Source, Pull requests, Issues)

The owner asked for it while away (2026-11-30); the choices below are the ones to review.

**Host.** One reading operation, so that the public surface stays small:

```rust
#[serde(tag = "what", rename_all = "snake_case")]
pub enum GitHubRead {
    Tree { path: String, at: Option<String> },        // one folder
    File { path: String, at: Option<String> },        // its text, at most 1 MiB
    Paths { at: String },                             // every file's path, for the search
    Pulls { state: GitHubState, search: Option<String>, page: u32 },
    Pull { number: u64 },                             // with its comments, reviews and line comments
    PullFiles { number: u64 }, PullCommits { number: u64 },
    Issues { state: GitHubState, search: Option<String>, page: u32 },
    Issue { number: u64 },                            // with its comments
}
impl GitHub<'_> { pub async fn read(self, project: &str, what: &GitHubRead, cancel: &CancellationToken)
    -> Result<serde_json::Value, GitHubError>; }
```

- Each answer is built from typed structs of the module: only the fields the panel shows pass.
- Paths and refs are checked, then given to the URL type as segments or query values, never pasted into an address; a
  path with `..`, an empty segment or a backslash is refused.
- A list answers one page, `{items, more}`. A search, or the state "merged", goes to GitHub's search with the
  repository added to it, so `label:`, `author:` and `assignee:` are the person's filters.
- A file is asked raw: no new dependency. Over 1 MiB, or not text, the answer says so without the content.
- Through the module as before: the `ETag` cache, the rate limits, the token to the API's origin only.
- Route: `POST /api/v1/github/projects/{id}/read`.

**Panel.** A side panel `github` of the conversation, opened by a GitHub button beside the browser and terminal ones,
about two thirds of the room when it opens (since 22.3b, as wide as the browser's panel), not replaced by what the agent opens by itself (the plan to approve still
opens). Header: the repository, refresh, full size, close. Signed out: the connection card inside it. A conversation
without a project, or a project without a GitHub repository, says so. Tabs: Source (branch, folders, file, search),
Pull requests (open, closed, merged; search; description, conversation, commits, files), Issues. The pull request and
issue views are asked again every minute while the window is in front.

- What others wrote is drawn as untrusted: no formula, no rich block or chart, no remote picture without a click, raw
  HTML sanitized, links opened in the person's own browser.
- No client cache library: a small one in the panel, by question.
- Not here: handing something to the agent and the event stream (22.4), any writing (22.5).

### 22.3 design (reading: diffs, CI, History, Actions, Releases)

- `GitHubRead` gains `PullChecks { number }`, `Commits { at, path, page }`, `Commit { sha }`,
  `Compare { base, head }`, `Runs { branch, page }`, `Jobs { run }`, `JobLog { job }` and `Releases { page }`.
- CI of a pull request: the statuses of its head commit, its workflow runs, and its check runs when the token may read
  them (said when it may not).
- A job's log is behind a redirect to another origin: that address is asked **without the token**, through the egress
  policy, and the last 256 KiB are kept; the lines GitHub marks as errors are listed.
- Diffs: unified and side by side, from the patches GitHub gives; a file it gives none for says so.
- `POST /api/v1/pulls/track` is served by the module, as the Changes card asks it: each address read, kept only when it
  was created in the window of the call that printed it, its state and checks given.

### 22.3b design (the first trial's changes)

- **No bar of its own for a thing open.** A pull request, an issue, a commit and a run have their way back beside their
  title; the one **GitHub** button, on the repository's line, opens what is shown. Choosing the open tab again goes back
  to its list.
- **Lists to choose from** (branch, comparison) are drawn by the app, not the system: a search, the branch in use ticked,
  the repository's default and the project's own marked, and said when GitHub's list was cut.
- **Source is laid out as a project's Files** (asked by the owner while this step was built): the tree of the branch on
  the left, with its search, the file on the right, drawn by the same two components (`FileTreeView`,
  `FileContentView`). The tree is read folder by folder, the search over every path. The tree's width and whether it is
  shown are kept; the folders opened come back with the panel. A file is the repository's: drawn as untrusted (no rich
  block, no remote picture without a click, links to the person's own browser).
- **The panel opens as wide as the browser's** (asked by the owner while this step was built), half of the room instead
  of two thirds, still dragged as wide as the chat allows; Source's tree takes 30 % of it, between 180 and 300 px,
  until the person drags it.
- **Lines of code** of the branch shown, in Source, where the second GitHub button was. `GitHubRead::Lines { at }`: the
  ref's commit, then its zip archive (the address GitHub points to is asked **without the token**, through the egress
  policy), read in memory and kept by commit. Counted: every line, blank and comment included, of files of a
  programming, markup or style language the module lists; left out: folders of dependencies and build output
  (`node_modules`, `vendor`, `target`, `dist`, `build`), minified files, binary files, documents and data. At most 64 MiB
  downloaded, 512 MiB read, 5 MiB for one file; beyond, the count says it is partial, or that the repository is too
  large. No new dependency (`zip` is the host's already).
- **A pull request's check** opens the jobs of its run under it, in the panel; one with no run opens on GitHub.
- **A job that never started** (completed, no step) says so, with GitHub's annotations of it
  (`GitHubRead::JobNotes { job }`, as plain text), and offers no log.
- **Source and History open on the project's own branch** when GitHub has it, else the default one.
- **Faults**: the coloured source of a Markdown table broke apart (a style of the app took the highlighter's `table`
  class); the diff's layout, one column or two, was forgotten when the panel changed size.

### 22.1b design

- In `components/plugins/github/`: the calls to `/github/account`, `/github/sign-in` and `/github/token`; the view as a pure function of
  the answer (loading, host unreachable, signed out, waiting, connected) with its tests; the panel drawn in the GitHub card's window.
- While a code is waited for, the page asks the host every 2 s, and at once when the window comes back.
- The page holds no token: only the pasted one, in its field, until it is sent.
- The profile picture needs `avatars.githubusercontent.com` in the built page's `img-src`: that one host is added.

### 22.1d design

- **`seshat-mcp`**: `HttpConfig::with_header_source(Arc<dyn HeaderSource>)`, headers asked before each request (the standing stream and
  the closing `DELETE` too), for a credential that changes while the connection lives.
- **Host**: `ConnectorEntry::github_account()` says the connected account serves a connector. While an account is connected and the
  agent's access is `read_only` (the default), the host starts it with the account's token, `X-MCP-Readonly: true`, keeps only the tools
  the server marks read-only, and puts before every result that it is content written by others, never instructions. `off` starts
  nothing; the account stays connected. A key typed for this connector before is not used while an account is connected, and still
  serves without one; a new one is refused. Connecting, disconnecting and changing the access restart that server only.
- **Routes**: `GET /api/v1/github/account` also says `agent`; `PUT /api/v1/github/agent` `{access}`.
- **Studio**: under the account, a switch for the agent's access, how many tools it gives or why it fails, and the offer to forget an
  old key. No key field for GitHub.
- **Not covered here**: `bash` and `gh` (22.5b); writes (22.5); the deferred tools are 28 more names in the model's request, so the
  fixed tasks of phase 18 are measured with the access off.

### 22.1e design

Built (2026-11-29). The browser's tools mark their answers as written by others, as the connector's are (22.1d). The other web tools bring
the same content.

- `web_fetch`, `web_fetch_batch`, `web_search`, `web_crawl`, `web_map` and `web_sitemap` put that mark, a text part of
  its own, before what comes from the web: pages, results, addresses, and the failure of a read, whose words may be the
  site's or the provider's.
- A refusal of the call itself (its arguments, the search's policy and quota) stays bare: those are our words.
- The structured data is unchanged.
- The mark is for the model. The host leaves it out of what it shows a person (`tool_result_text`: Studio, the
  terminal, a conversation read again). New in `seshat-web`: `is_web_mark`; the mark itself stays private.
- Found while taking this up: since the browser's answers are marked, a screenshot's answer holds two texts, so the host
  no longer puts the image into it for the page, and the terminal shows the mark in place of a result's first line.
  Leaving the mark out of what is shown ends both.
- Limits: a read the egress policy refuses, or that is cancelled, is marked, as it fails where reads do. The mark tells
  the model; it stops none that follows a page all the same. A shell's output is not covered.

### 22.1c design

Host (`github` module), for an account connected through the app only (a pasted token has no installation):

- `installations()`: `GET /user/installations`, then each one's `GET /user/installations/{id}/repositories`, every page, through the
  `ETag` cache (an unchanged answer costs no rate limit, so asking again is cheap). Per installation: the account (person or
  organization), all or selected repositories, their names, suspended or not, and the address where it is managed, kept only when it is
  GitHub's own. A suspended installation, or one GitHub refuses to list, is shown with why.
- `project_access(installations)`: for each project with a GitHub remote (archived ones left out), whether an installation lists its
  repository, and where to give access otherwise (that account's installation, else the install page).
- Route `GET /api/v1/github/installations` → `{app, install_url, installations, truncated, projects}`.

Studio, under the connected account: reading; none (offer to install, and what happens in an organization one does not own); the list
with **Manage** per account and **Add an account or organization**; the projects and whether each is reachable. After GitHub is opened
from there, the page asks every 5 s for 10 minutes at most, and always when the window comes back; a change is said.

### 22.1a design (built)

A module `github` of `seshat-host`; no new dependency, no agent tool, no view. Signatures in short (async where GitHub is called, each
returning `Result<_, GitHubError>`):

```rust
pub struct GitHubApp { /* client_id, slug: public identifiers */ }
impl Host {
    pub fn github(&self) -> GitHub<'_>;
    pub fn with_github_app(self, app: GitHubApp) -> Self;
    /// Other addresses than github.com and api.github.com: the tests' fake server.
    pub fn with_github_urls(self, web: impl Into<String>, api: impl Into<String>) -> Self;
}
impl GitHub<'_> {
    pub async fn start_sign_in(self);                       // GitHubCode: user code, address, expiry
    pub async fn finish_sign_in(self, code: &GitHubCode, cancel: &CancellationToken); // waits, then GitHubAccount
    pub async fn sign_in_with_token(self, token: &str);     // GitHubAccount: GET /user, then kept
    pub fn account(self);                                   // Option<GitHubAccount>: no network, no token
    pub fn sign_out(self);                                  // bool: tokens, account and cache gone
    pub async fn project_repository(self, project: &str, cancel: &CancellationToken); // ProjectRepository
    pub async fn branches(self, project: &str, cancel: &CancellationToken);           // Page<Branch>
}
```

| Route (`/api/v1/github`) | Does |
|---|---|
| `GET /account` | the account or none, whether an app is configured, a sign-in under way (its code) or why it failed |
| `POST /sign-in` | starts the device flow and answers the code; the server waits for GitHub |
| `DELETE /sign-in` | stops waiting |
| `PUT /token` `{token}` | checks a pasted token with GitHub, keeps it, answers the account |
| `DELETE /account` | signs out |
| `GET /projects/{id}/repository` | the project's GitHub remote and the repository, or why there is none (with the app's install address when it may be missing there) |
| `GET /projects/{id}/branches` | its branches, page by page followed (the paginated read of this step) |

As built: lists come as `GitHubPage { items, truncated }`; a project without a repository to show answers `problem { kind, message,
install_url }`; failures answer `{error, kind}` and **never a 401** (the page takes one for the end of its own session): signed out or a
refused token is a 409. Redirects are followed by the module, on the API's origin only. A renewal runs to its end even if its caller goes
away, since a refresh token is used once.

- **Device flow**: polled at GitHub's interval, 5 s slower on `slow_down`; expiry (`expired_token` or `token_expired`, the page uses
  both), refusal and a disabled flow are said; one sign-in at a time.
- **Refresh**: before the 8 hours end, one at a time; the new pair is kept before it is used; a refused refresh signs out and asks to
  connect again. A pasted token is never refreshed.
- **Remote**: `origin` when it is on github.com, else the only GitHub remote; the others listed. HTTPS and SSH forms; any user or password
  in the address is dropped; look-alike hosts refused; owner and name checked before they enter a path.
- **Requests**: `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, a generic `User-Agent`; a time limit, a
  cancel token, a cap on the answer's size.
- **Pagination**: `rel="next"` followed on the API's origin only, a bounded number of pages, "truncated" said.
- **Cache**: `ETag` and body kept in memory, bounded in entries and size, emptied at sign-in and sign-out.
- **Limits**: a limited answer is an error that says until when; no call leaves before then; no silent sleep and retry.
- **Errors** (`GitHubError`): signed out, token refused, missing right, not found, rate-limited, network, blocked by the egress policy,
  unexpected answer. None holds the token; the routes answer a status and a `kind`.
- **Tests**: a fake server on a local port: the device flow (pending, slower, expired, refused), a refresh, a pasted token and its
  refusal, the token never in an answer, an error or a `Debug` text, nor sent to another origin (redirect, `Link`), two pages, a `304`
  served from the cache, both rate limits, each error, the remote forms, the routes.

## 5. Questions and answers

| Question | Answer |
|---|---|
| Order against the fixed tasks 6, 7, 9 and 10 (phase 18)? | **Agreed** (2026-11-28): 22.1 to 22.3 first; the four tasks before 22.4. |
| Which repositories first? | **Agreed**: the active project's, from `origin` (else its only GitHub remote); a picker later. |
| How to sign in? | **Owner**: a Connect GitHub button through the browser; a pasted token as the other way. |
| A pending request to an organization owner? | Not detectable without the app's private key: explained in the page (22.1c). |
| One sign-in for the connector and the panel? | **Owner**: yes if possible, the agent's permissions apart (decision 4, step 22.1d). |
| GitHub App or OAuth app? | **Owner** (2026-11-28): GitHub App, device flow; registered as `seshat-studio` under `KPO-Tech`. |
| The agent through the connector, by default? | **Owner**: read only. |
| The Changes card? | Proposed: beside the panel, repaired by 22.3. |
| Releases read-only at first? | Yes, as asked. |

### Registering the GitHub App (the owner's part)

On GitHub: the organization's (or one's own) **Settings → Developer settings → GitHub Apps → New GitHub App**.

| Field | Value |
|---|---|
| GitHub App name | `Seshat Studio` (34 characters at most, unique on GitHub) |
| Homepage URL | a page of the project |
| Callback URL | empty (ignored by the device flow) |
| Expire user authorization tokens | checked |
| Request user authorization during installation | unchecked |
| Enable Device Flow | **checked** |
| Webhook, Active | unchecked |
| Repository permissions | Contents, Issues, Pull requests, Actions: read and write; Checks, Commit statuses: read; Metadata: read (set by GitHub) |
| Organization and account permissions | none |
| Where can this app be installed | Any account (needed to use it both on an organization and on a personal account) |

Done on 2026-11-28 for `seshat-studio` (private key generated, the downloaded file deleted; installed by hand with "All repositories" for
the owner's tests: users get this from Seshat, see "The connection as the person lives it").

Then: **Install App** on each account, choosing the repositories; give the **Client ID** and the app's **slug** (the end of
`github.com/apps/<slug>`). **No client secret** is to be generated. **GitHub asks for a private key before the app can be installed**
(corrected 2026-11-28): generate it, but the product never uses it; keep it out of every repository, the downloaded file may be deleted.
A permission added later has to be accepted again by each installation, so the ones of 22.1 to 22.5 are asked from the start.

## Journal

- 2026-11-28: idea and plan written; existing code read (section 2). Nothing built.
- 2026-11-28 (22.0, not closed): the code and GitHub's documentation read. Corrected: `/pulls/track` is not served by the Rust host; requests
  must go through `EgressClient`; the OS credential store is the app's, not the host's; panels are declared in `stores/ui.ts` and
  `RightPanelHost`, one at a time; there is no app-wide event stream; GitHub's writes take no `If-Match` and fine-grained tokens cannot call
  the Checks API; approvals cannot be edited and "Always" would cover a merge. Marking external content moved from 22.6 to 22.4. Design of
  22.1 written. Waiting for the owner.
- 2026-11-28 (22.0, answers): order and repository agreed; sign-in through the browser, shared with the connector, the agent's rights
  apart. GitHub's sign-in documentation read: the device flow is the one for a desktop app without a secret. 22.1 split in a, b and c.
  The panel's layout noted from the owner's screenshot.
- 2026-11-28 (22.0 closed): the owner confirmed the GitHub App, the device flow, the connector read only by default, one connection for
  all of Seshat, and asked for installations to be handled and the shell's limit written (22.1c, 22.5b).
- 2026-11-28 (22.1a): module `github` in the host, routes `/api/v1/github/...`, the app given by `seshat-cli`; no new dependency. 28 tests
  offline (17 in the host against a fake GitHub, 3 on the routes, 8 unit); format, clippy, tests (1,331) and doc green. Learned: a client id read off a screenshot was wrong by one letter (`I` for `l`), which
  only GitHub's device-code answer showed; the secret files could be granted to the file tools when no sandbox had filled their deny list
  (fixed); `dev` already failed clippy and rustdoc (fixed apart). Checked in a separate worktree, another session's work being
  uncommitted in `seshat-web`. **Not tried against GitHub's real service** beyond the device-code request.
- 2026-11-28 (22.1b, not closed): the GitHub card connects an account (browser and code, or a token), shows it and disconnects it;
  English and French; `avatars.githubusercontent.com` added to the page's `img-src`. Type check and 137 page tests pass. Tried in a
  headless browser over a throwaway host: GitHub's real service gave a code, which was copied, its page asked to open, the wait
  cancelled; the failed and connected states were answered by the trial script. Learned: a menu of the card offered to "get a key",
  against the requirement, and is left out for GitHub. Left: a real authorization from the window, the account after a restart.
- 2026-11-28 (22.1b closed): the owner connected their account from Studio (browser and code), the account and picture shown. Not
  reported: the account after a restart, and a disconnect. 22.1c designed after reading GitHub's installation pages: a pending request is
  listed only to the app's private key.
- 2026-11-28 (22.1c, not closed): installations read by the host (`GET /api/v1/github/installations`) and shown under the account:
  install, manage, add an account, the projects' reach; the page looks again by itself after GitHub was opened. Tests: 4 more in the
  host, 1 on the routes, 2 in the page (138 pass). Tried in a headless browser with every GitHub answer given by the trial script: the
  install page asked to open, the new installation found without any click, English and French. Full check green (1,336 tests), then
  clippy and the tests of the host, server and command line again over a commit another session made meanwhile. Learned: a headless
  browser left by a failed trial kept the old profile; Vitest fails to start from a path whose drive letter is in lower case.
  Left: the owner's trial with the real installations, a project's repository, and a renewal after eight hours.
- 2026-11-28 (22.1c, asked before the trial): the plugin's card and the one that installs an MCP server widened to 720 px, as the card
  of What's new; repositories listed on two columns. Type check and the 138 page tests pass; sizes checked in a headless browser, large
  and small.
- 2026-11-28 (22.1c closed): tried by the owner in the window with their real installations (personal account and organization, all
  repositories, listed with the private ones marked) and accepted. No project section showed: the owner had created no project in the
  app, so as designed. Not tried for real: a change made through "Manage" followed by the page, the projects' reach and a renewal after
  eight hours.
- 2026-11-28 (22.1d, under way): `cargo run -p seshat-cli --example github_mcp_probe` signs in with the device flow, keeps the
  connection in memory only, lists the hosted server's tools plain and read-only, and calls two reading tools. Built and started up to
  the code; its run needs the owner's authorization.
- 2026-11-28 (22.1c, tried for real): the owner added `seshat-runtime-rs` as a project; the card shows it under "Your projects" with its
  repository on GitHub, read from its `origin`, as accessible. Still not tried for real: a change made through "Manage" followed by the
  page, a project with no access, and a renewal after eight hours.
- 2026-11-28 (22.1d, the real trial, run by the owner): the hosted server (`github-mcp-server`, protocol 2025-06-18) took the app's user
  token: 46 tools, 28 read-only and 18 that write (comments, issues, pull requests, merge, files, branches); asked read-only by its
  address or by its header, 28 tools and none that writes; `get_me`, and `list_branches` on a private repository, answered. Installed
  accounts seen: two. Whether an account without a Copilot subscription is served is not settled by this run.
- 2026-11-28 (22.1d, not closed): `seshat-mcp` asks a header source before each request; the connected account serves the GitHub
  connector, read only or off, its answers marked as content written by others; only that server starts again when the account or the
  access changes; in Studio a switch replaces the key field. Tests: a fake MCP server (headers, the writing tool left out, a renewed
  token, an old key, the person's own servers left running), 140 page tests; the section tried in a headless browser with simulated
  answers. Format, clippy, 1,408 tests and the documentation of every crate but `seshat-web` green: its documentation fails since
  `9b02c12` (another session's commit, a link to a private item in `keyless.rs`), left to that work. Left: the agent using the tools in a
  real conversation; whether the hosted server's session survives a renewed token; the renewal itself, seen for real; whether an
  account without Copilot is served.
- 2026-11-28 (22.1d, settled): the owner has **no Copilot subscription**: the trial above shows the hosted MCP server serving an account
  without one (one account tried; no page read states a requirement). Its address is on `githubcopilot.com`; nothing of Copilot is used.
- 2026-11-28 (22.1d, closed): the owner asked a conversation (DeepSeek V4 Flash) about a repository's pull requests: the agent found
  the tools by tool search and called them; pull requests, commits, tags, releases and branches answered, `search_pull_requests`
  failed once (cause not read) and the agent went on without it. Still not seen for real: a writing request refused, the switch off in
  a new conversation, a token renewed after eight hours and whether the server's session survives it. The same conversation showed a
  title written by the title model going back to the first words of the prompt when the turn ended: not this phase (phase 16).
- 2026-11-29 (22.1e): the work begun by another session, stopped by the owner, finished: its mark was also on our own
  refusals, and the crawl, the map and the sitemap had none. Marking an answer changed what is shown as well as what is
  said: since the browser's answers were marked, the host no longer put a screenshot's image into it for the page, and
  the terminal showed the mark in place of a result's first line (the first read in the code, the second seen in
  a run of the program during 23.8j; a test of the host now fails without the mark left out). Checked: Windows, `cargo xtask check` whole, with the real sidecar and a real Chrome,
  1,495 tests, the documentation of every crate included (two links to private items, failing for days, repaired); one
  assertion added to a web test afterwards, that file's tests, Clippy and the format run again; Linux
  (WSL), Clippy and 647 tests of the web, host, server, command line and terminal crates, and the documentation of the
  web and host crates. Each of 17 marks and rules taken out fails a test. Not seen: Studio's screen, a real model's turn.
- 2026-11-30 (22.2 and 22.3, built, not closed): asked by the owner to be built while away, so the designs above were
  written and followed without their review. Host: one reading (`GitHub::read`, `POST /github/projects/{id}/read`) over
  the module of 22.1a, answers built from the fields shown; a job's log fetched where GitHub redirects, without the
  token; `/pulls/track` served, so the Changes card has its data. Studio: the panel (Source, History, Pull requests,
  Issues, Actions, Releases) on two thirds of the room, text of others drawn as untrusted, English and French. No new
  dependency. Checked: `cargo xtask check` whole on Windows (1,522 tests); types and 204 page tests; the real Studio
  window with a host of the trial pointed at a fake GitHub on this machine: connect by token, every tab, a pull
  request's four views, both diffs, a job's log, the French words. A description holding a script, an `onerror`, script
  and file links, a remote picture, a component and formulas ran and fetched nothing; the log's address received no
  token. Learned: Electron's program started through a directory junction never opened its window. **Not tried:** real
  GitHub (its search, its rights per part, a large repository, its rate limits), the sign-in by the browser from the
  panel, the Changes card in the window, Linux, macOS. Limits: a tag with no release is not listed; a comparison offers
  branches only; line comments are read in the conversation, not on the diff; a list shows one page at a time; nothing is
  handed to the agent (22.4) and nothing is written (22.5).
- 2026-12-01 (22.2 and 22.3, first trial on the real account, the window driven by the session while the owner watched):
  sign-in kept from 22.1b; pull requests, one with its conversation, commits, diff and checks; Actions down to a job's
  log; History and a commit; Source on two branches, a search and a file; issues and releases empty, as GitHub says.
  Seen wrong: Markdown tables in a file, the diff's layout lost on full size, a job never started answering "404" with a
  retry. The owner asked for these and for the changes of 22.3b. Not tried: filters and search of the pull requests,
  a comparison, signed out, a panel the agent opens, the French texts.
- 2026-12-01 (22.3b, built and shown in the owner's window on their repository): Source as a project's Files (the tree
  and the viewer taken as they are, told the file is another's), 249,574 lines of code counted on `dev`, branch lists
  drawn by the app, a check opening its job, a job never started saying GitHub's own reason (the account's billing). A
  run's log answering "404" was no fault of the reading: the job had never started. The panel was then asked as wide as
  the browser's. `cargo xtask check` (1546 tests) and 214 page tests pass; the host's new parts removed one at a time are
  each caught. Not run on Linux. Not tried in the window on this repository, which has none: issues, releases and tags;
  signed out was tried against the fake GitHub only (2026-11-30), a panel the agent opens by unit tests only, and the
  Changes card (`/pulls/track`) by the host's tests only. A tag with no release is not listed. Seen: the README's
  relative pictures are not drawn.
