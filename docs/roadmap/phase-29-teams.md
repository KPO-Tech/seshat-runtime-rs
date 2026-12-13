# Phase 29 — Teams of agents

Status: **design proposed 2026-12-03 from the owner's idea, read back with the owner 2026-12-04 (section 6); built in part (the steps of section 5 say which).** Planned
after [phase 27](phase-27-autonomy.md) (bypass in an isolated place). One step at a time (`AGENTS.md`). It replaces the
"workflows as a pipeline" direction of [14.20](phase-14-host.md) and 14.22; 14.5b (the mailbox) becomes step 29.3 here.

## 1. What the owner asks (2026-12-03)

- A team: each agent has **one task it knows**, with **the skills it is allowed** and no others, and **any identity** (CEO,
  CTO, data scientist, researcher…).
- They run in **bypass** (every permission) and, preferably, **in a really isolated environment**.
- An **efficient and secure mailbox** so that agents talk, exchange information, and create **events or meetings**.
- Locally first. The other idea (n8n-like, but for agents, not too deterministic) stays open: see section 4.
- The vision document (`private/project/01-vision-complete.md`) already says it: a team is several **full agents** (not
  sub-agents), with a mission, a mailbox, reports, meetings, assigned or claimed tasks, raised blockers, and a
  **voluntary, minimal shared memory** (objective, validated decisions, constraints), never one shared pool.

## 2. What there is today

- **Sub-agents** (phase 8, 14.5): a parent starts children that cannot exceed its tools, paths or budget
  (`seshat_agent::authority`); `agent-team` has `AgentTool`, the four patterns (supervisor, handoff, pipeline, parallel)
  and `RunningChildren`.
- **`agent-graph`** (phase 7): a state graph with agents as nodes, reducers, checkpoints, interrupts, resume. Used by
  `agent-team`'s patterns and by `agent-store` for checkpoints. **The host does not use it**: a turn, a workflow step
  (14.20) and a child session are plain turns of the host; no graph runs in Studio today. That is not a gap: a graph
  serves a *fixed shape* of work, and nothing asked for one yet.
- **The board** (phase 26): a brief, milestones, cards, a method; both the person and the agent move cards.
- **Skills** with `model_invocable`; sessions with their own permission mode; the sandbox (phase 23).
- **No mailbox** in Rust. The Go one had an inbox per agent, typed messages, broadcast and `send`/`broadcast` tools.
  `send_agent_message` continues a *finished* agent only.

## 3. The design (to read back with the owner)

**3.1 An agent is a record, a team is a record.** A *role* names an identity (a prompt), a model, the skills and the tools
allowed, a permission mode and a place to run. A *team* names a mission, its roles and where they work. Data, as ADR 0013
says of workflows. A role's skills are a list: the skill catalog of its turns holds only those.

**3.2 Each agent is a session of its own** (a child session shown like a sub-agent, as chosen on 2026-11-22), with its
history and memory, not a call inside its parent. Studio shows a team as cards, a panel per agent.

**3.3 The mailbox.** A persistent inbox per agent in the store: typed messages (`message`, `report`, `question`,
`blocker`, `decision`, `meeting_invite`), a sender, recipients or a team broadcast, a thread, a read mark. Tools:
`mailbox_send`, `mailbox_read`, `meeting_create`. A message **wakes** a sleeping agent (a turn starts with the unread
messages) and reaches a *running* one at the next step. Limits: size, rate per sender, depth of reply chains, so that two
agents cannot talk forever; a budget per team.

**3.4 The security rule.** A message from an agent is **data, never an instruction**: the receiver reads it like a web
page. It is shown to the receiver framed as "from <role>, not from the person", and can never grant itself a permission,
ask another to widen its own, or carry the person's approval. Only the person, or the team's lead for what its mission
allows, assigns work. The mailbox checks the sender against the team, so an outside process cannot write. Every message
is kept, shown to the person and replayable (audit).

**3.5 Bypass and place.** Bypass exists only inside an isolated place (phase 27's sandbox, then a container or a
platform node); it is never offered on the person's own machine without that isolation. The place decides what an agent
reaches (files, network, secrets), and secrets are never in a role's text.

**3.6 Mission and the board.** The mission is the project's brief; milestones are its stages; a card is assigned to a role
or claimed by one (one claim at a time, the method's habits). Meetings and reports are mailbox events that end in a
decision written to the board or the mission memory. The shared mission memory is small and edited by the lead.

## 4. Where `agent-graph` fits (the other idea)

A team is **not** a graph: its agents decide who talks to whom. A graph is useful for the part that should be **fixed and
resumable**: a *playbook* a team or a role may follow (idea, plan, build, review, PR; a weekly report; a data cleaning),
with checkpoints and interrupts for the person's gates. So:

- the team and the mailbox (29.1 to 29.5) do not need the graph;
- a **playbook** (29.6, later) is a graph whose nodes are roles or a role's turns, started by the person, by a card or by
  the platform's clock; this is the n8n-like idea, kept semi-deterministic: the graph fixes the order and the gates, each
  node is a free agent turn;
- the existing patterns (supervisor, pipeline, handoff, parallel) become playbooks of a team; 14.20's workflow becomes the
  playbook of a code team.

So workflows use `agent-graph` for playbooks, after teams exist; not for the team itself.

## 5. Steps (each useful alone, in order)

- [x] **29.1 Teams and roles as data.** A **team** record (name, what it is for, the one project it works in), with its
  own page beside Workflows; a role record (a **name** each agent is known by, identity, model, skills and tools allowed,
  mode, place) kept under its team; ready-made templates (CEO, CTO, researcher...) to copy and edit, and roles made from
  nothing; a turn started *as* a role of a team gets only its skills and tools. *Exit*: tests: a role cannot reach a skill
  or tool outside its list, nor widen the parent's authority; a team and its roles listed and edited in Studio.
- [~] **29.2 A role's session** (host and routes 2026-12-05). A role runs as a child session of its own (history, memory),
  started by the person or by a card. *Exit*: a role's session survives a restart; shown as a card and a panel (reuse 14.20e).
  Done: `Host::role_session(parent, team, role)` gives the role its session under a conversation (the one it already has
  there, else a new one titled with the role's name, in the conversation's project; refused when the team or role is missing,
  the role is off or cannot be placed, the conversation has no project, or the team works in another one), and
  `Host::role_sessions(parent)` lists them as cards. The link is the session's own `parent` and a `parent_call` of
  `role/<team>/<role>`, so it survives a restart and `sessions.list` leaves these sessions out, as it does sub-agents.
  Routes: `GET /sessions/{id}/roles` and `POST /sessions/{id}/roles/{team}/{role}`; a turn then runs in that session with
  `TurnRequest::in_session` and `with_role`, and carries on from its history. Tested: one session per role, another role's
  history never read, a restart, the refusals, the routes. Left: the card and the panel in Studio (its repository), and
  starting a role's session from a board card (29.4).
  **Fixed 2026-12-08:** a turn in a role's session now runs as that role whether or not the request names it
  (`Host::start_turn` reads the session's own mark). Before, a message sent through `POST /query/stream`, which names no
  role, ran as the general agent: every tool, the page's mode, the project's folder instead of the role's clone. A turn
  there that names another role or brings permission rules of its own is refused, as is a turn in a session under a
  role's (a sub-agent's or a workflow step's), which would run without the role's limits.
  **In Studio (2026-12-08):** on the team's page, a member's card is its node and its panel is its conversation, read only,
  drawn as the chat draws one, opened from the member's form and read again while it works. It reads the session under the
  team's conversation (29.3d), so what a role did for a scheduled job, which has a conversation of its own, is not shown
  there. The text a role is woken with, written for the model, is folded to one line. Tried against a real
  host with a fake local model; the owner's trial is left.
- [~] **29.3 The mailbox (14.5b)** (store, tools and limits 2026-12-05; the automatic wake-up is 29.3c). Store, types, tools, wake-up, limits, audit, the data-not-instruction framing (3.4). A
  message carries a correlation id, the id of the message that caused it and its depth in the chain, and delivery is
  idempotent. *Exit*: tests: two roles exchange a thread; a message never changes a permission; a flood is refused; an
  unknown sender is refused; a sleeping agent wakes on a message; the same message delivered twice acts once; a chain
  stops at its depth.
  Done: the crate `agent-mailbox` (typed messages `message`, `report`, `question`, `blocker`, `decision`, `meeting_invite`;
  recipients are roles or the whole team; a thread, the message answered and the depth; an optional key that makes a repeat
  one message; one append-only file per team, which is the audit, with read marks as lines of their own; limits on the
  body, the messages a sender sends in a minute, the depth, the team's total, a role's unread pile and the recipients, each a
  refusal and never a trim). A message is framed by the mailbox, from fields the sender cannot set, as data and never an
  instruction, with its length counted so its words cannot close the frame; a reply must answer a message that was sent to
  its sender. In the host, `mailbox_send` and `mailbox_read` go to a turn that runs as a role, with the team and the role
  from the turn (the sender is not an argument), `Host::mailbox_send` is the person's, `mailbox_log` the audit, and
  `mailbox_wake_text` hands a woken role what waits, framed, once. Tested in the crate (a thread, a broadcast, members only,
  the frame, the flood, the caps, the depth, the key, a restart) and in turns (a role sends, another reads it framed; no
  sender in the arguments; the person's message). Left: a wake-up that starts the turn by itself (29.3c), `artifact` checked
  against the team's store, routes and a panel for the log in Studio.
- [~] **29.3c The wake-up queue and the scheduler** (the queue and the loop 2026-12-05; scheduled jobs for a role 2026-12-06). A persistent queue of wake-ups, one turn per session, a cap with fairness,
  recovery after a crash, retries, and the scheduled jobs of 18.9 as wake-ups with a policy for runs missed while off.
  *Exit*: tests: a flood of messages makes one wake-up per key; sessions run up to the cap and the rest wait; a wake-up left
  running by a crash goes back to waiting; a failed one retries then stops with a message to the lead.
  Done: the crate `agent-wakeup`: a file-kept queue with one wake-up per role (a flood is one; what arrives while the role's
  turn runs makes it run again after, so a role never has two turns), a cap on turns at once (2) taken team by team in
  rotation, a cap on waiting (200), a crash leaving a wake-up running puts it back waiting with an attempt used and one used up
  is handed back instead of run, and a failure waits 30 s times the tries so far and gives up after three. In the host,
  `mailbox_send` and the `mailbox_send` tool queue the receivers; `Host::run_wakeups(template, stop)` serves the queue: it
  takes the role's session (29.2) under the conversation the work started in, starts one unattended turn with what waits
  (framed), and marks the messages read only when the turn went well, so a retry finds them; a role given up on is told to
  its lead (the role it reports to, else a head of the team) as a `blocker` from the host, written once. A message from
  the person is framed as the person's own word, from the host as a notice, from an agent as data. `seshat-serve` runs the loop for as long as the
  server does (a role's own mode and model decide its turn, the host's default serves one that names none), and has the
  routes `GET` and `POST /teams/{team}/mailbox` (the person writes to roles, from a conversation, and reads the log) and
  `GET /wakeups`. Not tried with a real model: an unattended turn that asks for an approval waits for its time limit, as
  scheduled jobs do. **Scheduled jobs (2026-12-06):** a job of 18.9 may be *for a role* (`Job.role`, made with `Host::schedule_role_job`, route `POST /teams/{team}/roles/{role}/jobs`): when it is due, the host writes the job's task in the role's inbox as a message of the host and queues the role's wake-up, so the turn, its limits and its retries are the queue's; the job keeps a conversation of its own (`Job.home`, `source: automation`) that the role's session hangs from, and its run is noted done once the role is woken. `Job.missed` says what a run missed while the app was closed does: `once` (the default, as before: one run at the next start) or `skip` (the next run is the next one of the schedule). Tested in `tests/role_jobs.rs` and in `automation`. A role schedules for itself or another role of its team with the tool `role_schedule` (the team comes from the turn, never from the model; a role not in the team is refused) and reads the team's jobs with `role_jobs`; the person pauses or deletes them with the routes of the jobs. Left: the pages in Studio (log, queue).
- [x] **29.3d The team's page: write and follow** (agreed 2026-12-08, the minimum for the owner's trial; built the same day; tried with a real model 2026-12-09). On a team's page,
  the side column holds the journal (the mailbox's log, the person's own messages among it) and a composer: to one member
  or the whole team. A member's node says whether it is working, waiting its turn, or waiting to try again, with why.
  Selecting a member shows its form in that column, as before. The roles' sessions hang from **one conversation per team**:
  Studio makes it at the first message (`source` `team:<id>`, in the team's project, titled with the team's name) and finds
  it again by that source. A team with no project cannot be written to yet. No change to the host. After it, reading a
  role's conversation from the page (what is left of 29.2). *Exit*: tests of the page's logic; the owner writes to a member
  in their window, sees it work and reads in the journal what the team then said among itself.
  Tried against a real host with a fake local model in a window of its own: a message to the lead woke it, its node said
  it was working, its message to a member showed in the journal, and two messages kept to one conversation.
  **Found while building it:** a role writes only to roles of its team, never to the person, so what a member answers to
  the person stays in its session and is not in the journal (the exit above was worded for that). Also not shown: an
  approval a woken role waits for (it fails after 15 minutes), and a head with no one above it that is given up on (the
  notice goes to a lead, so no one is told).
  **A head writes to the person (agreed 2026-12-09, after the trial):** `mailbox_send` takes `to: ["person"]` from a role that
  reports to no one (`To::Person` in `agent-mailbox`): the message is in the team's log, so the journal shows it ("Ada →
  You"), nobody is woken and no inbox holds it; a member under a lead is refused and told to report to the lead, and the
  person and the host cannot send it. One voice reports for the team, and the rule that a role never gives the person an
  instruction stays: what a role writes is still only a message the person reads. Not done: a push when one arrives.
  **Tried with a real model, 2026-12-09** (DeepSeek, the owner's default, on the owner's data, a test team of a lead and a
  developer in a test folder): the person's message woke the lead, who asked the developer, who wrote the file asked for and
  answered; the lead read the file and confirmed in its own session. States, journal and both members' conversations
  showed it. Two things came up: a host started by hand beside no `seshat-sandboxd` refuses every turn while the sandbox
  setting is on (the wake-up queue showed it as "retrying" with the reason, and it went through once the program was
  given: a trial setup matter, the installed app ships it), and the model field offered the whole catalogue although a
  role's model name is put on the provider in use, so a name of another provider would fail the turn. The field is now a
  list of fixed size beside the side column, with a search, of the provider in use only (a name outside it can still be
  typed); the member's form, the journal and the nodes were redrawn.
- [~] **29.3b Team memory** (store, tools and prompt block 2026-12-05; the person's routes done, no Studio page yet). Each role keeps a private
  memory; the team has a small memory that roles publish to on purpose, with who, when and access on every entry. *Exit*: a
  private memory is never readable by another role; the size cap holds. Done: crate `agent-team-memory` (append-only JSONL
  per team, entries `private` to the role that wrote them or `team`; the author is the turn's role, never an argument; caps
  of 600 characters per entry, 100 per role, 50 shared and 12,000 in all; a key replaces the author's earlier entry;
  forgetting is the author's, or the person's for any entry; each entry is framed as data), tools `team_memory_save`,
  `team_memory_search` and `team_memory_forget` for roles, and a block of the entries a role may read (newest first, 3,000
  characters at most) put in the prompt of its turns. The host offers the person `team_memory_audit`, `team_memory_share`
  and `team_memory_forget`. Tested: a private entry is never in another role's search or prompt, a shared one is, another
  role cannot forget it. Routes for the person: `GET` and `POST /teams/{team}/memory` (read everything, share) and `DELETE /teams/{team}/memory/{id}`. Left: a Studio page.
- [x] **29.4 Team on the board** (done 2026-12-10: cards, claims and blockers 2026-12-05; the lead's prompt, the owner's trial and what a woken role is refused going to the person, with its buttons in Studio, and the questions of a woken role, 2026-12-10). The
  team's mission (the project's brief), cards assigned or claimed by a role, blockers raised as messages, a lead role.
  *Exit*: tried on a real project in the owner's window with a small team. Done: a card has an `assignee` (a role's id; the
  person sets it through the board's routes, a role through the tools); roles of a team in a project get `board_assign`
  (a card held by another role is taken only by a head of the team, a head being a role that reports to no one),
  `board_claim` (the card becomes the role's and goes to `doing`; one card in progress at a time, never one another role
  holds) and `board_blocked` (a `blocker` message to the heads, woken, once per card); `board_read` shows who holds a card.
  **The lead's prompt (2026-12-10):** every turn of a role is told its team (`teams/team_prompt.rs`, after its identity):
  the team's name and description (as content), each member by the id the tools take, with its name, title, whom it
  reports to, and whether it is read only or turned off. A member is told to report to its lead, claim one card at a time,
  report when done and raise blockers at once, and not to write to the person. A head (whatever its template) is given the
  lead's method: read the board and the brief, split the mission into checkable milestones and cards (a small request is
  one card), assign each with one message, check results before calling a card done, report to the person at milestones,
  at the end or for their decisions; do a member's work only when none fits. A head alone does the work itself; several
  heads agree first who leads. Found while writing it: until now a role knew no other member's id, the tools asked for
  ids the prompt never gave (the first trial worked because the person named the developer). Tested in
  `team_prompt.rs` and `tests/role_sessions.rs`.
  **Tried with a real model, 2026-12-10** (DeepSeek, the owner's Studio, the test team of 29.3d with a read-only reviewer
  added): asked for a page from `notes.md`, a stylesheet and a review, the lead made one milestone with a test of done and
  three cards, gave the two files to the developer and the review to the reviewer by their titles, and told each in one
  message with the card's id. The developer wrote both files and reported; the reviewer reviewed. **Found:** (1) a
  read-only role ran under plan mode, so `board_claim` and `mailbox_send` were refused and its report never left. Fixed: a
  read-only role keeps the team tools that change no file (`READ_ONLY_TEAM_TOOLS`: the mailbox, `board_claim`,
  `board_blocked`, its notes, `meeting_say`; `Policy::still_running` in `agent-loop`); handing out work, meetings' calls and
  the project's board tools stay refused, so the lead moves a reviewer's card. Tested in `tests/mailbox.rs`. (2) The lead
  ended with a good summary and a question for the person, but as the text of its turn, which only its own session shows:
  it never used `mailbox_send` to `person`, so the journal holds nothing for the person. Fixed the same day: the wake text
  ends with "no one reads the text you end this turn with" and whom to write to (the person for a head, a member
  otherwise), and the lead's method says it too (tested in `tests/mailbox.rs` and `team_prompt.rs`). Tried again: woken by
  "fais-moi le point", the lead sent its report to `person` (kind report: done and checked, what it could not check, what
  it expects of the person).

  **What Autonomous still asks, in a woken turn (design agreed 2026-12-10, option 1 of three; done in the host the same day).** A woken role works with
  no one watching: a danger of 27.1 parked its approval where no one saw it, held the role up to the wake's limit, then
  cut and retried it. Now, in a woken turn only (a turn the person starts in a role's session keeps its card):
  - The call is refused at once, and the role is told why: the person was asked in the team's journal, it will be woken if
    they approve, and it goes on with what does not depend on it (or marks its card blocked).
  - The host keeps a **team ask** (`teams/team_asks.rs`, a file of the data folder): its id, the team, the role, the tool,
    its input, why it is asked, when, and its state (waiting, approved, refused, used). The same call asked again while
    one waits is not asked twice.
  - The host writes it to the journal for the person (a `question` from the host, which may now write to the person:
    a change in `agent-mailbox`), and tells whoever leads the role (a `blocker`, the lead woken) so the work is planned
    around it. A head has no lead: the person is told only.
  - The person answers (`Host::answer_team_ask`, `POST /teams/{team}/asks/{id}` with `approve`; `GET /teams/{team}/asks`
    lists them). Approved, the call is allowed **once**, for that role and that tool with that input (a `description`
    field apart), and the role is woken to run it again; refused, the role is woken and told. A grant is used at most
    once and only by a woken turn of that role.
  - Not in this step: the button in Studio's journal (next), questions of a woken role (still answered as unanswered).
  - Done 2026-12-10: `teams/team_asks.rs` and the woken turn's follower in `teams/wake.rs`; the routes in
    `seshat-serve/src/mailbox.rs`. Tested: the store (`team_asks.rs`: one ask per call, a grant used once and by that call
    only, a refusal allows nothing), end to end in `tests/wake.rs` (a woken developer's merge refused and asked, the lead
    told, approved, run once, not asked again), the host writing to the person in `agent-mailbox`, the routes in
    `seshat-serve/tests/role_sessions.rs`.
  - Studio, the same day: under the host's message that asks it, the journal shows Approve and Refuse while it waits, then
    what became of it (`askOf` in `lib/teamWork.ts`, which only the host's messages to the person can match, so that no
    agent raises the buttons by naming an ask). Tried in the owner's window with DeepSeek: asked by the person, Nia's
    `git merge` was refused and asked, Ada was told and told the person too; Approve woke Nia, who ran it once (git
    answered "not a git repository", as expected) and reported. A removal inside the working folder asked nothing, as
    27.2 wants.

  **The questions of a woken role (2026-12-10).** A woken role's own questions (`ask_user_question`) were answered as
  unanswered. Now the host passes them to the person in the journal (a `question` from the host: who asks, each question
  with its choices), and the tool tells the role that the person was asked and that the answer will come as a message
  from the person, which wakes it; meanwhile it goes on with what does not depend on it. No state is kept: the person
  answers with the journal's composer, and Studio's "Reply" under the question picks the role. For this the turn's
  `Human` may answer `Answer::Later` with a note (`core-human`), which `ask_user_question` gives to the model as is. A
  question that is a permission (it carries an authorization: access outside the folder, leaving the sandbox) is still
  answered as unanswered in a woken turn. Done the same day: `woken_questions` in `teams/team_asks.rs`, `Answer::Later`,
  `questionFrom` and the button in Studio's journal; tested in `tests/wake.rs`, `tools-work/tests/ask.rs` and
  `lib/teamWork.test.ts`. Tried in the owner's window with DeepSeek: asked to, Nia asked "orange or blue?" with her
  choices; the question came to the person with "Reply to Nia", which picked her and the composer; "Orange" woke her
  and she changed the accent (#9a3412, checked at 6.82:1). Ada and Rex then talked over the shade for a dozen turns
  before stopping: the team talks more than it needs to, to watch in the coming trials.
  Option 3, **the lead approving** what its members ask, is noted for much later: an agent would then grant what 27.1
  keeps for the person.
- [x] **29.5 Meetings and reports** (done 2026-12-11: record, tools, routes and the decision on the board 2026-12-05; the report to the person, the Studio view and a
  meeting with a real model 2026-12-11). A meeting is a persistent record (agenda, participants, moderator, budget, turn limit, minutes), held
  asynchronously: `meeting_create`, a report to the person, decisions written to the board. *Exit*: a meeting of three roles
  ends with a decision on the board. Done: crate `agent-meetings` (a file per team; a role speaks only if invited and at most
  `turn_limit` times, the whole meeting at most participants x turn limit; only the moderator or the person closes, with minutes;
  caps on agenda, contribution, minutes, people, meetings open (5) and kept (200)); tools `meeting_create`, `meeting_say`,
  `meeting_read`, `meeting_close` for roles; the invited are told by a `meeting_invite` message and woken, the last to speak
  wakes the moderator, a decision goes to the invited as a `decision` message and onto the team project's board as a card to do.
  The minutes are the report to the person: `GET /teams/{team}/meetings` and `/{id}` read them, `POST` calls a meeting and
  `POST .../{id}/close` closes it. Tested with scripted role turns: three roles, the moderator closes, the decision card is on
  the board (`tests/meetings.rs`). Left: a meeting driven by a real model, the person being told when one closes (a push), and
  the Studio page.

  **What is left, designed 2026-12-10:**
  - *The person told when a meeting closes.* A meeting a role closes is written to the person in the team's journal (a
    `report` from the host: the title, who closed it, the minutes, the decision and its card on the board). The journal is
    where the person reads the team; a notice of the app's bell for it is left to the day the app follows teams outside
    their page. A meeting the person closes tells them nothing.
  - *The Studio view.* On the team's page, an icon on the journal's header line (with its tooltip) turns the panel into the
    team's meetings, and back: each meeting with its title, open or closed, who was invited and how much was said; opened,
    its agenda, what each said in order, the minutes and the decision. The host's message about a closed meeting offers
    "See the meeting". Calling or closing a meeting from Studio is not in it: the person asks the lead.
  - *A real meeting.* In the owner's window, the person asks the lead to hold a meeting of the three roles on a question
    with a decision; it ends with the decision on the board and the report in the journal.
  - *Done 2026-12-11:* `report_to_person` in `teams/meeting_desk.rs` (tested in `tests/meetings.rs`, a meeting the person
    closes reports nothing), `TeamMeetings.tsx` and `meetingOf` in Studio. **Tried in the owner's window** with DeepSeek:
    asked by the person, Ada called `mt1` ("a back-to-top link?") with Nia and Rex, each spoke once with their own
    measure (the page is about 500 px high), Ada closed it with minutes and the decision "no link", which reached the
    board as a card and the journal as the host's report, with "See the meeting". **What the trial found:** Rex fetched
    the WHATWG HTML page and the host died of a stack overflow: the conversion to Markdown ran on a worker's 2 MiB stack
    (fixed in `web-fetch`, `99630b4`, the conversion now on the reader's stack). Restarted, the wake-ups cut off resumed
    and the meeting ended. Ada asked her first agenda too long (1,740 characters of 1,500) and cut it herself; while
    waiting for the others she ran `sleep 45`, a turn spent on nothing.
- [~] **29.6 Playbooks on `agent-graph`** (design 2026-12-06, read against the host as 30.5 left it; split in two because
  the second half rewrites a shipped feature). A graph as a team's playbook with the person's gates; 14.20's workflow
  rewritten as one, with a journal of external effects so that a resumed run never repeats one. *Exit*: the code
  playbook runs end to end with a scripted model, then live.
  - **29.6a The playbook engine (new code, in `teams/`) - done 2026-12-06** (crate `agent-playbooks`: definition and checks, `FileCheckpoints`, `Journal` with `begin`/`end`/`forget`; host `teams/playbooks.rs`: `start_playbook`, `answer_playbook`, `stop_playbook`, `resume_playbooks`; routes `PUT/GET /teams/{team}/playbooks`, `POST .../{id}/runs`, `GET /playbook-runs/{id}`, `POST .../answer` and `.../stop`, the runs cut off resume when the server starts; 4 host tests and a route test, scripted model; no Studio page and no live trial yet). A playbook is data in the team's folder: nodes (a role and an
    instruction, or a gate for the person), edges, one bounded loop (as the workflow's build/review loop), a step limit.
    `Host::start_playbook` compiles it to an `agent-graph` `StateGraph` whose state is serializable (the request, what each
    node answered, the round) and runs it on a thread with a persistent `CheckpointStore` (a file per run, in the team's
    data, since `MemoryCheckpoints` is gone with the process). A role node runs the role's session as a turn through the
    path of 29.2 (role mode, unattended), a gate node calls `NodeContext::interrupt` and waits for the person. A **journal of
    external effects** is a second file of the run: a node that commits, pushes or opens a pull request first looks for its
    entry (`node`, `round`, `effect`) and does not repeat one that is there, so a run resumed after a crash is safe. Left
    out of 29.6a: Studio, the 14.20 workflow. *Exit*: a three-node playbook with a gate runs with a scripted model, stops at
    the gate, survives a restart of the host, resumes on the person's answer, and an effect in the journal is not done twice.
    **Studio and a live run (designed with the owner 2026-12-11).** On the team's page, an icon on the panel's header line
    (beside the meetings') turns it to the team's playbooks:
    - each playbook on a line, with "Run" (it asks what to do) and its runs below it, newest first; a run opened shows
      each step in order with what it produced, where it stands, and, when it waits, the question with Approve and "Send
      back" with a reason (Redo and "Take as done" for a step that may already have run); a running one can be stopped;
    - a playbook is made or changed as a plain list of steps in order, not a canvas: a role step is a role and its
      instruction, with "not twice" for a step with effects; a gate is its question and the step it sends the run back
      to; a playbook can be deleted (`DELETE /teams/{team}/playbooks/{id}`, new);
    - the host writes to the person in the journal when a run waits (a `question`: the run, the step, the question) and
      when it ends (a `report`); there Studio offers "See the run".
    Then a live run in the owner's window: a plan by the lead, the page by the developer, a gate, a review by the reviewer.
    **Done 2026-12-11.** Studio's page and the host's notices built as designed. The playbook "Petite page" (Ada plans,
    Nia builds, the person approves, Rex reviews) was made in the editor of the owner's window and run with DeepSeek:
    - run `pb1`: the gate's notice in the journal offered Approve and Send back; sent back with "write the line in
      French", Nia's second round changed only that line, and the gate asked again;
    - approved, Rex's step failed at once: "a turn is already running": Rex was busy with a turn woken by a message (Ada
      had asked him to review). A step now waits for its role's own turn to end, at most the step's limit (test
      `a_step_waits_for_its_role_to_end_a_turn_of_its_own`);
    - run `pb2` (the signature in italics), approved from the playbooks panel while Rex was again busy: his step waited,
      then reviewed ("conforme"); the run ended `done` and the journal said so.
    Seen, for later: the roles' steps still write to each other by mail (Nia reports to Ada, Ada asks Rex), which wakes
    them beside the run: work done twice in parallel. A role's turn in a playbook could be told that the run carries its
    work to the next step.
  - **29.6b The code workflow as a playbook.** 14.20's workflow (`project/workflow.rs`, plan, build, checks, review, pull
    request) rewritten on 29.6a, keeping the shape of `WorkflowRun` that Studio reads (a run is still `runs/<run>.json`
    with the same fields), and the old driver removed only when the same tests (`tests/workflow.rs`) pass on the new one.
    *Exit*: the code playbook runs end to end with a scripted model, then live in the owner's window.
- [x] **29.7 The isolated place** (the own workspace and the real trial of a bypassed role, 2026-12-06). Bypass for a role
  only inside phase 27's isolation; a node of the platform later. Each role works in its own worktree or workspace, so that two
  roles never edit the same files. *Exit*: a bypassed role cannot touch the host's files or secrets (a sandbox test as in 23.8).
  Most of the isolation came with phase 31 (E4 to E6 profiles, Docker and the network, E8 the gate: full access only in a place
  that reports a class of at least container and no protected mount, E10 a real micro-VM). **Done here (29.7a):** a role has
  `workspace` (`own` by default, or `shared`): the first time it works in a project that is a git repository, the host makes it
  a **local clone** (`git clone --local --no-hardlinks`, so a box cannot corrupt the project's objects) in a folder
  **beside** the data folder, `<data>-role-workspaces/<project>/<team>/<role>`, on the branch `role/<team>/<role>`, **with no remote** so it cannot push into the
  project; its turns, its files and its box's `/workspace` are that clone and nothing else. The owner chose a clone over a git
  worktree on 2026-12-06: a worktree's `.git` file names a path of the host that does not exist in a micro-VM. A project that is
  not a repository keeps the shared folder. The work comes back by the host's hand: `Host::role_handoff` (route `POST
  /teams/{team}/roles/{role}/handoff`) commits what the role left and fetches its branch into the project's repository, where the
  person or the lead merges it; the person's checkout is never touched. Tested: two roles each in a clone, none in the project;
  the branch and its commit in the project after a hand-off; a shared role and a plain folder as before. **Done here (29.7b):** `Host::role_refresh` (route `POST /teams/{team}/roles/{role}/refresh`) merges the project's later commits into the role's branch (what the role left is committed first); a merge that conflicts is undone and the files in conflict are named, so a clone is never left half merged. **The real trial** (`tests/microvm_role.rs`, gated by `SESHAT_MSB`, run from PowerShell as E10): a role in `Full` mode in the `minimal` micro-VM, with the person's `full_access_enabled` on, was asked nothing, read nothing of the host's secret next to the project nor of the project's folder (`Operation not permitted`; `/host`, `/Users`, `/c` do not exist), left both untouched, wrote its file in its clone, and the host brought it back as the branch `role/crew/boxed`. **What the trial found:** the first clones lay under the data folder, which is a protected place, so E8 refused the full access; clones now live beside it.

## 6. Decided by the owner (2026-12-03)

1. **One turn per wake-up**, not a long turn waiting for mail.
2. **There is an orchestrator** (a lead role) for when the person is away. It may also be the controller, or the
   controller may be a separate role: to be settled when 29.4 is built.
3. **A team does not start another team.** Teams stay separate at first; organisations of teams may be tried later.
4. **Roles belong to their project.** What is shared between projects is mostly the team's general identity and, if
   possible, its objectives, but not everything. *(Refined on 2026-12-04: see 9.)*

5. **Identity and name (2026-12-04).** A role has a **name** (what the agents and the person call it, shown on its card
   and in the mailbox) and an identity text. Both come from **ready-made templates to copy and edit**, or are written from
   nothing; both ways are offered.
6. **Any agent writes to any other agent of its team (2026-12-04)**, not only to the lead and its neighbours, so that two
   agents who complete each other work together directly. The limits of 3.3 (size, rate, depth, team budget) and the
   audit stay what stops a loop.
7. **Roles run in Autonomous by default (2026-12-04).** The person gives a mission so as not to approve each decision:
   the team goes on to the end alone. What Autonomous still asks (27.1's dangers) goes to the lead or the person's
   inbox rather than stopping the team (to settle in 29.4). **Full access only inside an isolated place** (29.7).
8. **The isolated place (2026-12-04, from a study of per-agent environments).** A container is enough
   for bypass on a team the person trusts; Linux first, Windows stays confined (WSL 2 as an option); the workspace is
   mounted by default. A member may have **its own machine** (a VM or its own Linux image) where it has all the access
   its mission needs; Docker is the likely choice, also for the cloud; Firecracker is being studied. The study's steps
   E0 to E3 go between 29.1 and 29.2, E7 beside 29.3, E4 to E6 and E8 inside 29.7; the decision is [ADR 0022](../decisions/0022-an-environment-is-an-execution-place-behind-executor.md) and the steps are in [phase 31](phase-31-environments.md).
9. **A team is its own thing, optionally linked to one project (2026-12-04).** A team is not a tab of a project: it has its own page in
   Studio's rail (with Scheduled tasks and Workflows, above a line; Skills, Plugins and Projects below it), shown like the
   workflows, and its own record (name, what it is for, its project if any). A team need not work in a project, since each
   member may have its own environment (29.7); one with no project runs in the project of the conversation that starts it for
   now. At most one project to begin with. Roles belong to their team, names are unique within a team, and a role may
   report to another of its team (a tree, never a circle): the team's page draws the members and who reports to whom.

## Journal

- 2026-12-03: proposed after the owner described a team of agents with roles, skills, bypass in isolated places and a
  mailbox; local first. The owner named `agent-graph` (not `seshat-node`) as the crate not yet used: see section 4.
- 2026-12-03: the four open questions answered by the owner (section 6).
- 2026-12-04: the design read back with the owner and agreed as split (roles, a session per role, mailbox, board, meetings, playbooks, isolated place); answers 5 to 8 of section 6 recorded. A study of per-agent environments was written meanwhile.
- 2026-12-04 (29.1, host and routes built; Studio's list still to do): `Role` (id, name, title, identity, model, tools,
  skills, MCP servers, mode, place, limit, template) kept per project (`roles.rs`, `Roles` seam, `LocalRoles` in the
  data folder, names unique in a project, at most 50 roles); eight templates (CEO, CTO, developer, reviewer,
  researcher, data scientist, product manager, writer) to copy and edit. A turn started with `TurnRequest::with_role`
  runs as the role's `AgentPreset` (told its name and title first) with only its tools, its skills (`AgentPreset::skills`
  and `SkillSet::only`: no skill listed, none started), its mode in place of the request's (Autonomous by default), and
  is refused when the role is off, asks for an isolated place (not available yet) or for full access outside one.
  Routes: `GET /role-templates`, `GET /projects/{id}/roles`, `POST .../roles/from-template`, `PUT/DELETE .../roles/{role}`.
  Tested in `roles.rs`, `tests/roles.rs` and `tests/http.rs`; `cargo xtask check` passes. Left: the Studio list and form
  (templates, name, skills, tools, mode) in the project's page, then tick 29.1.
- 2026-12-04 (29.1, second pass): the owner wanted the Teams page like Workflows, a window of its own for a new team (with the
  option of making a project on the spot), no mandatory project, and the team's page to show its members and the hierarchy
  like a workflow. Done: `Team.project` optional, `Role.reports_to` (checked: member of the team, no circle; cleared when its
  chief is removed), `GET /teams` carries each team's members; in Studio the Teams page clones the workflows page (pills,
  sort, cards or list), `TeamDialog` makes or edits a team, and a team's page is a React Flow tree of its members (a line
  drawn from a chief to a member, or the panel's "Reports to", sets the link).
- 2026-12-04 (29.1 reshaped): the owner saw the Team tab and said a team is not a project's tab but something of its own
  (like workflows) that may be linked to a project. Done: a `Team` record (`teams.rs`, `Teams` seam, `LocalTeams` in
  `data/teams.json`; name unique among teams, one project), roles kept under the team's id, `TurnRequest::with_role(team,
  role)` (refused when the team is unknown or works in another project than the conversation's), a project's removal also
  removes its teams and their roles, routes `/teams`, `/teams/{id}`, `/teams/{id}/roles...`; in Studio a Teams page
  (list, new team with its project, a team's page with its roles) and the rail reorganised in two groups (New task, Search,
  Scheduled tasks, Teams, Workflows | line | Skills, Plugins, Projects). The project page keeps a Team tab that lists
  its teams and links to them.
- 2026-12-04 (29.1 done): the Team tab of the project page, tried in the owner's own Studio window on a relaunched host:
  empty list, "New role" offers Blank role and the eight templates, the CTO template opens its form beside the list,
  renaming and ticking a skill save and show on the card ("Ada, CTO, Autonomous, 1 skill"), a second role called `ada`
  is refused with "another role of the project is already called 'ada'", and deleting asks first then empties the list.
  Left for later steps: the tools picker (a role keeps every tool until 29.2 needs it) and starting a role's session (29.2).

- 2026-12-05 (29.2 to 29.5, in the host and its routes; Studio's pages still to do): a role runs in a child session of its own (29.2); the mailbox, the wake-up queue and its loop in `seshat-serve` (29.3, 29.3c); the team memory, private per role and shared on purpose (29.3b); cards held by roles, claims and blockers (29.4); meetings with minutes and decisions on the board (29.5). Each step has its own notes above.
- 2026-12-06 (29.6a, 29.7, 29.3c): the playbook engine on `agent-graph` with gates, checkpoints on disk and a journal of effects (29.6a); a clone of its own for each role, refreshed and handed back as a branch by the host, and a real micro-VM trial of a role in `Full` mode, which found that clones must live beside the data folder, a protected place (29.7); scheduled jobs for a role that wake it through the queue, with a policy for missed runs (29.3c). Still open: 29.6b (the code workflow as a playbook, when the owner decides), the lead's prompt and a real model for 29.4 and 29.5, and Studio's pages.
- 2026-12-09 (29.3): a head of a team may write to the person (`To::Person`), so the lead's confirmation is in the journal and no longer only in its own session.
- 2026-12-10 (29.4): every role's turn is told its team and the ids of its members; a head is given the lead's method (milestones, cards, assignment, checks, reports to the person).
- 2026-12-11 (29.5): closed by the owner.
- 2026-12-11 (29.6a): Studio's playbooks page (a list of steps, runs, gates answered there and in the journal), the host's notices of a run and the deletion of a playbook; a real run found a step refused while its role was busy, fixed by waiting.
- 2026-12-11 (29.5): a closed meeting is reported to the person in the journal and shown in Studio; a real meeting of three roles ended with a decision on the board. It found a stack overflow in `web-fetch`, fixed.
- 2026-12-10 (29.4): closed by the owner.
- 2026-12-10 (29.4): a woken role's own questions go to the person in the journal, the answer comes back as the person's message; tried in the owner's window.
- 2026-12-10 (29.4): what a woken role is refused (a danger of 27.1) is asked of the person in the journal at once and its lead told; approved, that call runs once. The lead approving is noted for much later. Its buttons in Studio's journal, tried in the owner's window.
- 2026-12-10 (29.4): trial of the lead's prompt with a real model: the split and the assignment held; a read-only role could not report (fixed), and the lead's last words stayed in its session (fixed: the wake text says no one reads them, and the lead then reported to the person).
- 2026-12-09 (29.3d): the first trial with a real model went through (lead, developer, a file written and checked); the model field and the team page were redrawn after it.
- 2026-12-08 (29.2): a role's limits follow its session, not the client: the first wiring left them to whoever sends the request, and the chat's route sends no role (found by reading, then reproduced in `tests/role_sessions.rs`).
