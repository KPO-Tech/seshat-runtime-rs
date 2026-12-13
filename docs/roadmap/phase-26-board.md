# Phase 26 — The project board

Status: **design agreed with the owner 2026-12-01, with the three choices recommended (section 5); 26.1 and 26.2 done.** It
designs step 14.14
([phase 14](phase-14-host.md), proposed by the owner 2026-11-21), which the owner asked to start now, before the
project notes (14.13). One step at a time (`AGENTS.md`).

## 1. What is asked (2026-11-21)

A large project is broken into parts, each a card worked on one after the other, as in an agile project: "clarify the
idea, a feasibility study", then "market analysis and a first architecture", and so on. A card moves through columns and
stays in progress until it is really finished, which may take days and many conversations. The person and the agents
both move cards. With SeshatCloud later, a team shares a project's board.

It is not the task list of a conversation (14.6): that one is the agent's short plan, gone with the conversation. A card
lasts, above the conversations.

## 2. What there is today

- Studio's project page shows a **Board** tab, greyed, "Coming soon" (14.9i).
- Projects are records of the host behind a trait (`Projects`), kept locally in one JSON file written atomically. A
  platform can give its own.
- A conversation belongs to a project by its folder. A workflow run (14.20) belongs to a conversation.
- The host asks the person for itself with permission cards (23.12).

## 3. Design (agreed 2026-12-01)

**A card**: an id; a title; a text in Markdown (what is to do, and when it is done); its column; its place in the
column; the conversations it was worked in; a link, if the person gives one (an issue, a pull request); when it was
made and changed; its moves, each with its date and who made it (the person or the agent).

**Columns**, fixed: *To do*, *In progress*, *To check*, *Done*. *To check* is where finished work waits for the
person.

**Kept** by the host behind a trait (`Boards`), as projects are, so that a platform can share one later. Locally one
file per project in the app's data (`boards/<project>.json`), written atomically. Nothing is written in the project's
folder. Every change is one operation (add, edit, move, remove) applied under a lock, so that the person and an agent
changing the board at once lose nothing; a whole board is never written from what a client holds. A project removed
takes its board with it.

**The agent**, in a project's turns only, has tools to read the board, add a card, edit one and move one. It may not
move a card to *Done* by itself: the host asks the person, with a permission card. In plan and read-only modes it only
reads. A card's text is shown to the model as content, not as instructions.

**Studio**: the Board tab opens: four columns, cards dragged between and within them (the browser's own drag and drop,
no new dependency; a "Move to" menu on each card for the keyboard), a "+" at the head of each column, and a card opened
in a panel on the right, the board staying in sight. From a card, "Work on it" opens a conversation of the project with
the card put in its input, not sent, and links the two; a card *To do* moves to *In progress*, and no card goes back.

**A card follows its work** (26.5): when the pull request its link names is open, the card moves to *To check*; when
the person merges it, to *Done* — the merge is their approval.

**Left aside**: synchronisation with GitHub Issues or Projects; sharing between people (SeshatCloud); sub-cards, links
between cards, due dates, labels; custom columns; a board for conversations outside a project.

### 26.1: the interface

In `seshat-host`, a module `board`:

- `Column`: `Todo`, `Doing`, `Checking`, `Done` (`todo`, `doing`, `checking`, `done`). `Mover`: `Person` or `Agent`.
- `Card`: `id`, `title`, `text`, `column`, `link` (none or an `http` address), `created_at`, `updated_at`, `moves` (each
  `at`, `from` — none when added —, `to`, `by`; the last 50).
- `NewCard` (`title`, `text`, `column`, `link`) and `CardChange` (`title`, `text`, `link`, each left as it is when
  absent; an empty `link` takes it off).
- The trait `Boards`: `cards(project)` in the order shown, column by column; `add(project, card, by)` at the bottom of
  its column; `change(project, id, change)`; `move_card(project, id, column, place, by)`, `place` counted from the top
  of the column and the bottom when past it; `remove(project, id)`; `forget(project)`.
- `LocalBoards`: a file `boards/<project>.json` for each board, `{"cards": [...]}`, written atomically; one lock for
  the changes. A file that cannot be read is said, never written over.
- `Host::boards()`, `Host::with_boards()`; `remove_project` forgets the board.

Limits: a title of 1 to 200 characters on one line, a text of 20,000, a link of 2,000, 500 cards a board.

Routes (`seshat-serve`), the person's: `GET /projects/{id}/board`; `POST /projects/{id}/board/cards`;
`PATCH` and `DELETE /projects/{id}/board/cards/{card}`; `POST /projects/{id}/board/cards/{card}/move`
(`{"column", "place"}`). An unknown project or card is 404.

### 26.3: the interface

Four tools in a project's turns (`seshat-host`, `board_tools`):

| Tool | Does |
| --- | --- |
| `board_read` (read-only) | the cards by column, each with its id, title, link and the start of its text; with a `card`, that one whole, with its moves |
| `board_add_card` (`title`, `text`, `column`, `link`) | adds a card, by the agent |
| `board_update_card` (`card`, `title`, `text`, `link`) | changes what is given |
| `board_move_card` (`card`, `column`, `place`, `reason`) | moves it, by the agent |

They need no approval of a call in any mode but read-only and plan, which refuse the three that write. **To *Done*** —
moved there or added there — the host asks the person with a permission card of its own (`Authorization::CardDone`:
the card's title and the agent's reason, needed for it; yes or no), also in the Autonomous mode. A new card that
would be refused anyway (its title, text or link) is refused before anyone is asked. Refused by the person, it is not
asked again for that card in the turn; with nobody to ask, it is refused. Leaving *Done*, or taking another place in
it, is a move like another.

A card's words are given back as content, with a line saying they are no instructions. Studio draws the permission as
its card (23.12).

## 4. Steps

- [x] **26.1 The host keeps a board**: the trait, the local store, the routes. *Exit*: tested: a card added, edited,
  moved and removed, its place in a column, two writers at once, a restart, a project removed. Done 2026-12-01.
- [x] **26.2 The Board tab**: columns, cards, dragging, adding and editing. *Exit*: tried in the owner's window.
  Done 2026-12-01, accepted by the owner.
- [ ] **26.3 The agent's tools**, and *Done* asked of the person. *Exit*: tested with a scripted model, then tried in
  the owner's window.
- [ ] **26.4 A conversation from a card**, linked both ways. *Exit*: tried in the owner's window.
- [ ] **26.5 A card follows its pull request**: open, *To check*; merged by the person, *Done*. Designed after phase
  22's reading of pull requests. *Exit*: set by that design.
- [ ] **26.6 Milestones above the cards** (agreed, section 6). *Exit*: tested, then tried in the owner's window.
- [x] **26.7 The working method of a project** (asked again by the owner 2026-12-02: advice, not a rule). *Exit*: tested,
  then tried in the owner's window.
- [x] **26.8 The project's brief** (proposed, section 8). *Exit*: tested, then tried in the owner's window.
- [x] **26.9 Dates on milestones** (agreed, section 9). *Exit*: tested; a board written before reads the same.
- [x] **26.10 The board's first level**: Timeline, Cards and Calendar over the milestones (section 9). *Exit*: tested,
  then tried in the owner's window.
- [x] **26.11 A milestone opens its own kanban**, and the line of milestones goes (section 9). *Exit*: tried in the
  owner's window.
- [x] **26.12 What an agent added is marked** (asked by the owner 2026-12-02). A card and a milestone keep who added them
  (`created_by`: the person or an agent); Studio marks what an agent added with a small robot and its words on hover, and
  shows nothing on what the person wrote. *Exit*: tested, then tried in the owner's window.

## What was looked at

[Vibe Kanban](https://github.com/BloopAI/vibe-kanban) (Rust and React, Apache-2.0), shown by the owner 2026-12-01 and
read at commit `85f224c`; nothing copied. Its company closed (announced 2026-04-10), the project goes on, and its board
needs its server, to host oneself.

- **Taken as ideas**: the same four columns; a card that moves as the work does (work begun, pull request open, merged);
  the card in a side panel and a "+" on each column; the card's title and text as the request put to the agent.
- **Not taken**: its agent's tools change a card's status without asking, *Done* included; a server with its database
  and synchronisation; the rewriting of a whole column's numbers at each move.
- **For later**: priorities, sub-cards and tags; a copy of the code (a Git worktree and a branch) for each card, so that
  two agents work without meeting; notes on the lines of a change, sent to the agent together.

## 5. What the owner chose (2026-12-01)

1. **Where cards are kept**: in the app's data, nothing in the project's folder.
2. **Columns**: the four, *To check* included.
3. **The agent's rights**: free to add and move cards, but to *Done*, which is asked of the person.

## 6. Milestones above the cards (agreed 2026-12-01)

The owner asked for levels: the project laid out in large steps, each with smaller objectives, tied together; or GitHub
issues in place of the small ones. Agreed: **two levels, no more**, drawn as one line above the columns (the owner's
option A; a second view, the steps as lines that unfold, only if the line is not enough).

A **milestone** (in French, *étape*) is a large step of the project ("a first version people can try"); a **card** is a
piece of work towards it. Smaller points inside a card stay a checklist in its text. Named *milestone* and not *goal*:
the host already has the goal of a conversation (18.11).

### 26.6: the interface

- `seshat-host`, `board`: `Milestone` (`id`, `title`, `text`, `reached_at`, `created_at`, `updated_at`), `NewMilestone`
  (`title`, `text`), `MilestoneChange` (`title`, `text`, `reached`; each left as it is when absent; `reached` true keeps
  the date of a milestone already reached, false reopens it). A `Card` gains `milestone`, a `NewCard` and a `CardChange`
  the id of one (empty for none). The trait `Boards` gains `milestones`, `add_milestone`, `change_milestone` and
  `remove_milestone`, which leaves its cards without one. A card given a milestone the board does not have is refused,
  and a change refused leaves the card as it was. Limits: 50 milestones, a title as a card's, a text of 20,000. A board
  written before reads the same, with none.
- Routes (`seshat-serve`): `GET /projects/{id}/board` gives `cards` and `milestones`; `POST` on
  `/projects/{id}/board/milestones`; `PATCH` and `DELETE` on `/projects/{id}/board/milestones/{milestone}`; the card's
  routes take `milestone`.
- How far a milestone is counted, never typed: its cards *Done* among its cards. That it is **reached** is the
  person's to say, from Studio freely; the agent asks them with the permission card `Authorization::MilestoneReached`
  (the milestone's title and the agent's reason; yes or no), as for *Done*.
- The agent: `board_read` gives the milestones with how far each is, each card naming its milestone;
  `board_add_card` and `board_update_card` take a `milestone`; `board_add_milestone`; `board_update_milestone` (title,
  text, `reached` with a `reason`). Plan and read-only modes refuse those that write.
- Studio: one line above the columns, "All" and each milestone with its count ("A first version 2/5"), a click to see
  only its cards, an edit button for the chosen one (title, text, reached or reopened, delete), a "+" to write one. A
  card names its milestone in small while none is chosen; its panel chooses it. A card added while a milestone is
  chosen takes it. The permission card and the board's calls in a conversation know milestones.

Left aside: reordering milestones (they stay in the order they were added), a card dropped on a milestone, the second
view, and a card of several milestones.

**GitHub issues in place of cards: not done.** The board works with no repository, no network and no account, and many
pieces of work are not issues (a study, a decision). Keeping two lists alike both ways is the hard part. A card already
holds a link; 26.5 follows its pull request. Later, if wanted, one way only: bring open issues in as cards, and an issue
with sub-issues as a milestone with its cards.

## 7. Proposed: the agile method, switched on for a project (asked 2026-12-01, not agreed)

**A switch of the project**, off at first, on the project's **Overview** page (the owner's choice, 2026-12-01), with the
text the agent is given shown beside it. On, the project's turns get the text below at the end of the system prompt; plan and read-only modes
get it too, their tools refusing what writes. Kept with the board. Not a global setting as Generative UI is: the method
only makes sense where there is a board. Not a skill: it governs every turn, and a skill is read only when the model
thinks of it.

The text proposed:

> **Working with the project board.** The board is the plan of this project, shared with the person. Keep it true.
>
> - Before work on the project, read the board and say which card the work belongs to. A question or a small fix needs
>   no card; for larger work that no card covers, propose one before starting.
> - Take the next card from the top of *To do*, of the current milestone, unless the person names one: the order is theirs.
> - One card at a time. Move it to *In progress* when you begin. Begin another only when it is in *To check*, or after
>   writing in it why it is blocked.
> - A card's title says the outcome; its text says "Done when:" with points that can be checked. A card should take one
>   sitting or so: split a larger one and say how. When a card is unclear, ask before building; say your plan in a few
>   lines first.
> - Work you discover goes to a new card in *To do*. Do not widen the card at hand without saying so.
> - Move a card to *To check* only after checking each "Done when" point, with the project's checks when it has some.
>   Write in the card what was done, how it was checked and what is left. *Done* is the person's: leave the card in
>   *To check* until they say the work is right.
> - When the person comes back to the project, say first what waits in *To check* and what is *In progress*.

The method is words, not a rule the host enforces: a limit of one card in progress is asked, not imposed.

**Order proposed:** 26.4, 26.6 (done), 26.8, 26.7, 26.5.

**Read for it** (2026-12-01): the [Kanban Guide](https://kanbanguides.org/english/) (2025: a limit on work in progress,
work pulled when there is room, an explicit definition of the workflow) and the
[Scrum Guide](https://scrumguides.org/scrum-guide.html) (2020: a definition of done, one goal at a time, items refined
into smaller ones); [Backlog.md](https://github.com/MrLesk/Backlog.md) (acceptance criteria on each task, a plan before
code, the person's review; its agent may mark done, ours may not); a practitioner's case for
[one task in progress for an agent](https://agentpatterns.ai/patterns/agent-design/wip-1-littles-law-agent-throughput/);
GitHub's [sub-issues](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/adding-sub-issues)
(100 under one issue, eight levels). The guides say nothing of agents, milestones under a board, or who marks done: those are
ours.

## 8. The project's brief (asked 2026-12-01, agreed 2026-12-02)

The owner notes that a project has no general description, no overall problem the agent can read, write or change, and
that this would help cut the project into good, logical milestones. Their idea: a text on the project's Overview,
just above the chat input, like a brainstorm; if there is none, the agent may take the initiative to write it — for a
project that already has files, clarifying it with the person first; for an empty, new project, by talking with the
person to set the whole scope.

**Proposed: a brief.** A text in Markdown (what the project is for, the problem it answers, for whom, what is in and what
is out, how success is told), at most 20,000 characters, kept by the host with the board (an unused field of a board
written before: it reads the same). It is not the project's description of 14.9h, which stays a line for the list.

- **Overview**: a card just above the chat input. Read as Markdown, a click to write in it, saved when left (as a card's
  text). Empty, it says what it is for in one line and invites the person to write it or to talk it through with the
  agent. After the agent has written it, a "Restore the previous text" keeps one step back.
- **The agent** has the brief at the end of the system prompt in the project's turns, bounded and given as content, not
  as instructions, and a tool to write it (`board_set_brief`, the whole new text). It writes without asking, since one
  step back is kept; it is told to keep what the person wrote and to clarify before writing.
- **The initiative**: the part of the method of 26.7 that says what to do with no brief: for a project with files, read
  them, draft a brief and show it to the person before writing it; for an empty project, ask the person a few questions
  at a time (what problem, for whom, what is in and out, what success looks like), then write the brief, then propose
  milestones from it.
- **Chosen by the owner (2026-12-02)**: the agent writes without asking, one step back being kept; every conversation of
  the project reads the brief, whether the method of 26.7 is on or not. The initiative above is in the brief's own text of
  the prompt (no brief: offer to write one), not waiting for 26.7.

## 9. Two levels, drawn apart (agreed 2026-12-02; replaces the line of section 6)

The owner found the line of milestones above the columns too thin. Agreed, after a mockup tried in the browser
(`tmp/board-deux-niveaux-maquette.html`, not kept in the repository): the board has **two levels**. Level 1 shows the
milestones; level 2 is the kanban of one milestone, as it is today. The data of 26.6 stays; what changes is how it is
drawn, and the milestones gain dates.

- **Dates.** A milestone gains `starts_on` and `due_on`, each a calendar day (`YYYY-MM-DD`) or none; a due day before
  the start is refused. `NewMilestone` and `MilestoneChange` take them (absent: left as it is; an empty text clears),
  the routes and the agent's `board_add_milestone` / `board_update_milestone` too, and `board_read` gives them. A board
  written before reads the same, with no dates.
- **Level 1, three views of the same milestones**, chosen by a selector at the top right and remembered per project:
  **Timeline** (the default; one bar per milestone from its start to its due day, its cards done over its cards),
  **Cards** (a card per milestone: state, title, cards done over cards, dates) and **Calendar** (a month, each
  milestone marked on its start and due days). A milestone with no dates shows in Cards and in a "No date" zone under
  the Timeline and the Calendar; none disappears.
- **State, never typed.** *Reached* is still the person's to say (26.6). Not reached, a milestone is *In progress* when
  one of its cards has left *To do*, else *Not started*. **Several may be in progress at once**, which is the point:
  several conversations at the same time. Once 26.4 links a conversation to a card, a milestone in progress shows how
  many of its conversations are open.
- **Cards with no milestone** are a group "No milestone" beside the others, opening its kanban like them.
- **Level 2.** A click on a milestone (a bar, a card or a mark) opens its kanban in the same tab, with a way back
  ("Board › the milestone's name"). The line of pills and its filter go; a card's panel keeps the choice of its
  milestone. A card added at level 2 takes the milestone being shown.

Left aside: dragging a bar to change its dates, dependencies between milestones, a week or year scale, reordering.

## Journal

- 2026-12-01: asked by the owner while the sandbox trial of 23.11 waits; the design above written from the idea of 14.14
  and what the host and Studio hold today.
- 2026-12-01: the owner agreed the design with the three choices recommended.
- 2026-12-01 (26.1, built): `seshat-host`'s `board.rs` and `seshat-serve`'s `boards.rs`, as the interface says. A
  card's link is taken only as an `http` or `https` address, since a page opens it. `cargo xtask check` passes in a copy
  of the repository holding this step over the last commit (1597 tests; the documentation built again after one link
  in a comment was put right); the board's tests and the server's pass on Linux. Of 21 parts removed one at a time,
  each is caught. Not tried: from Studio, which has nothing for it yet (26.2); two programs changing one board at once,
  which the lock does not cover (as for the projects' record).
- 2026-12-01: after Vibe Kanban, the owner agreed the side panel and the "+", the move of 26.4 limited to a card *To
  do*, and 26.5, a merge by them counting as their approval of *Done*.
- 2026-12-01 (26.2, built and tried, waiting for the owner's word): the project page's Board tab
  (`pages/projects/detail/board/`), the side column of the page given up to it. The page places a moved card as the host
  does and reads the board again after each change. Type check, the page's 247 tests and its build pass. In the owner's
  window, on a project made for it: cards written with the "+", opened, their text read as Markdown, a link refused and
  then taken, moved by the panel, by their menu and by dragging, one deleted after confirming, the same after a reload.
  Seen there and corrected: the cards showed the Markdown's marks; Escape in the text saved what it was to give up. The
  drags were made with the page's own drag events, the channel that drives the window having no real mouse; not tried: a
  drag by hand, the French words, a narrow window.
- 2026-12-01 (26.2, done): the owner accepted it.
- 2026-12-01 (26.3, built and tried, waiting for the owner's word): the four tools in `seshat-host`'s `board_tools.rs`,
  `Authorization::CardDone`, its words in `seshat-serve` and Studio's permission card. A tool that only asks for one of
  its columns needs no approval of a call: its name goes with the tools that show the person a card of their own, and
  plan and read-only modes still refuse those that write. `cargo xtask check` passes (1611 tests); the board's tests and
  the server's pass on Linux; the page's type check, 251 tests and build pass. Of 15 parts removed one at a time, each
  is caught. In the owner's window, with their model (DeepSeek V4 Flash), on the project of 26.2: the agent read the
  board and added a card without a question; asked to mark a card done, the permission card came; denied, the card
  stayed and the agent said what it thought remained; asked again, accepted, the card went to *Done*, by the agent. Seen
  there and corrected: the card gave the agent's reason before the name of the card. The calls show under "Other" with
  their raw names. Not tried in the window: the other modes, the French words.
- 2026-12-01 (26.3, the display, asked by the owner): the board's calls are a family of their own in Studio, a line each
  (what was done, the card, its column), opened as the columns of a reading or the words written on a card. The page
  reads them from the call and the host's answer, which now ends with the card's title: nothing else of a call is kept
  with a conversation. `cargo xtask check` passes (1611 tests); the page's type check, 256 tests and build pass. In the
  owner's window, in English and French. Seen there and corrected: a card's text drawn at the size of an answer. A
  refused move names its card only once opened.
- 2026-12-01 (26.6, built and tried, waiting for the owner's word): option A, as agreed. Named *milestone*, not *goal*,
  which the host already uses for a conversation. `seshat-host` (the milestones, a card's milestone, the agent's two
  tools and `board_read`'s lines), `seshat-human` (`Authorization::MilestoneReached`), `seshat-serve` (the routes, the
  permission's words) and Studio (the line above the columns, the milestone's panel, the card's choice, the tools' lines
  and the permission card). `cargo xtask check` passes (1618 tests; three long tests were cut in two for Clippy); the
  board's tests and the server's pass on Linux; the page's type check, 261 tests and build pass. Of 14 parts removed
  one at a time, each is caught (a date kept in seconds needed a test that waits a second). In the owner's window, with
  their model: two milestones written by hand, four cards given one from their panel, one milestone chosen (its cards
  only, the count "0/3", its edit button, its panel); then the agent added a milestone, gave a card to it and asked to
  declare another reached: the permission card came and, accepted, the milestone was reached. Not tried in the window:
  a milestone reached by the person, deleted, or renamed; the French words of the line; a refusal of the permission.
- 2026-12-02: the owner agreed the two levels with the Timeline as the default, a click opening the kanban in the same
  tab, several milestones in progress at once, and "No milestone" and "No date" as above. Steps 26.9 to 26.11 written;
  nothing built.
- 2026-12-02 (26.9, built, waiting for the owner's word): `Milestone` gains `starts_on` and `due_on` (`YYYY-MM-DD`, a real
  day, leap years included; a due day before the start is refused, and a refused change changes nothing). `NewMilestone`,
  `MilestoneChange` and the agent's two milestone tools take them (absent leaves, empty clears); `board_read` ends a
  milestone's line with `, from <day>, due <day>`, which Studio's `lib/boardTools.ts` reads. The routes needed no change.
  `cargo xtask check` passes; the page's `boardTools` tests pass. Nothing drawn yet (26.10).
- 2026-12-02 (26.10, built, waiting to be tried in the owner's window): Timeline (the default), Cards and Calendar over
  the milestones' days (`pages/projects/detail/board/Milestone{Overview,Timeline,Cards,Calendar}.tsx`, the maths in
  `lib/board.ts`), the view kept per project; what has no day in a "No day" zone, the cards with no milestone as "No
  milestone"; the milestone's panel takes its two days. A click opens that milestone's kanban with a "Milestones" way
  back, a first sketch of 26.11 (the line of pills is still there). With no milestone the board opens on the columns.
  Type check, the page's 287 tests (12 on the days, the weeks and the states) and the build pass. Not tried: in the
  window, the French words, a narrow window.
- 2026-12-02 (26.11, built, waiting for the owner's word): seen by the owner on 26.10, the line of pills and its filter
  went (`MilestoneBar` removed); the way back is an arrow, then the milestone's title, its state, how far it is, its
  days and the edit button (`MilestoneHeader.tsx`). A milestone removed meanwhile brings the person back to the first
  level; with no milestone the board opens on the columns, with a "+" to write the first. The owner's trial project's
  board (`essai-26-2`) was replaced by a realistic one: five milestones with days (one reached, two in progress, one
  not begun, one with no day) and fourteen cards, two with no milestone; the old file is kept in the session's notes.
- 2026-12-02 (26.12, built, waiting for the owner's word): `Card` and `Milestone` gain `created_by` (a board written
  before reads none; a card then falls back on its first move). The agent's tools add as the agent; a request cannot say
  who adds (`NewMilestone.by` is never read from a body). Studio marks it on a card, a milestone's tile, its line of the
  Timeline and its header. The owner also asked for the agents' tools to use the board: they exist since 26.3, 26.6 and
  26.9 (read, add and update cards and milestones, with the days); what more is wanted is to be told.
- 2026-12-02 (26.8, built, waiting to be tried in the owner's window): `Brief` (`text`, `previous`, `written_by`, `written_at`)
  kept with the board (nothing written while unwritten); `Boards` gains `brief`, `set_brief` (the same text changes nothing,
  not even the step back; 20,000 characters) and `restore_brief`. Routes: the board's `GET` gives `brief`, `PUT` and
  `POST .../restore` for the person. The agent's `board_set_brief` (refused in plan and read-only modes) and, at the end
  of every project turn's system prompt, the brief as content, or what to do with none. Studio: a "Project brief" card
  on the Overview above the input (Markdown, a click to write, saved when left, a robot and "Restore the previous text"
  after the agent wrote it) and the call shown in conversations. Tests: the host's (the step back, the limit, an old
  board, the tool, the prompt with and without a brief, the modes), the server's route, the page's. Not tried: with a
  real model, in the owner's window, the French words.
- 2026-12-02 (26.7, built, waiting to be tried in the owner's window): **on at first**, not off as section 7 proposed,
  because the owner called the missing method "crucial for projects"; a switch on the Overview turns it off. The text is
  `board_tools::METHOD` (habits, "not rules": read the board and say which card the work belongs to; take the top of "To
  do" of the milestone under way; one card in progress; "Done when:" points; discovered work goes to a new card; "To
  check" only after checking each point; "Done" is the person's; say what waits when the person comes back). The host
  enforces none of it. `Board.method` (`None` means on), `Boards::method` / `set_method`, `project_prompt` (method, then
  the brief) at the end of every project turn's system prompt, plan and read-only modes included; the board route also
  gives `method: {on, text}` and `PUT /projects/{id}/board/method` sets it. Studio: a "Working method" row under the brief
  with the switch and the text to read.
