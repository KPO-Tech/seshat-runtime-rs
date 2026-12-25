# Roadmap

This is **the** plan. Work follows it in order, one step at a time. A step is done when its exit criteria pass and the
validation in `AGENTS.md` is green; then tick its box in its phase file, add the date and one line of what was learned to
that file's journal, update the status column below, and move on.

Changing the plan is allowed and expected, but explicitly: edit these files in their own change (`docs: ...`), say why,
and keep the order coherent. Do not start work that is not a step here. A lasting choice gets an ADR in
`docs/decisions/`.

Each step lists where to look first. "Go" paths are in `../../seshat/seshat-runtime`, "Wayland" paths in `../../references/agents-cli/wayland-core`.
They are references to read, not code to port (see `AGENTS.md` for the copy rules).

Status legend: `[ ]` to do, `[~]` in progress, `[x]` done. One file per phase, each with its own journal: read the index,
then only the phase you work on.

## Phases

| Phase | Status |
|---|---|
| [Phase 0 — Foundation](phase-00-foundation.md) | done |
| [Phase 1 — Core types (`seshat-core`)](phase-01-core-types.md) | done |
| [Phase 2 — Models (`seshat-model`)](phase-02-models.md) | done |
| [Phase 3 — Tools (`seshat-tools`)](phase-03-tools.md) | done |
| [Phase 4 — Agent (`seshat-agent`)](phase-04-agent.md) | done |
| [Phase 5 — Safety](phase-05-safety.md) | done |
| [Phase 6 — State](phase-06-state.md) | done |
| [Phase 7 — Graph (`seshat-graph`)](phase-07-graph.md) | done |
| [Phase 8 — Teams (`seshat-team`)](phase-08-teams.md) | done |
| [Phase 9 — Capabilities](phase-09-capabilities.md) | done |
| [Phase 10 — Hosts (only when phases 1 to 8 are done)](phase-10-hosts.md) | done |
| [Phase 11 — Core tools (after the real runs)](phase-11-core-tools.md) | done |
| [Phase 12 — seshat-code, the first app](phase-12-seshat-code.md) | closed (ADR 0017): the GPUI app is archived; the terminal client takes its place (phase 19) |
| [Phase 13 — Local models (Ollama)](phase-13-local-models.md) | done (asked first, before 12.3b) |
| [Phase 14 — The host (`seshat-host`) and what it needs](phase-14-host.md) | in progress. Done: 14.0 to 14.9 (Studio, on Electron since ADR 0018), 14.9b, 14.15 to 14.18, 14.21 and 14.24 to 14.28. Left: images, voice and OCR (14.10); the workflows' design step (14.20f); Linux (14.23: a, b, c and e done, d and f partial, g to do). Proposed, no steps yet: 14.5b, 14.12 to 14.14, 14.19, 14.22. 14.11 superseded (ADR 0016) |
| [Phase 15 — Local models from Hugging Face, and the crates for the other model kinds](phase-15-models-and-downloads.md) | done but 15.6 (images, audio, embeddings: later) |
| [Phase 16 — Session titles on a small local model](phase-16-session-titles.md) | 16.0 and 16.0a done (16.0a, 2026-11-28: a title written during a turn is kept); 16.1 later |
| [Phase 17 — Audit of the agent against the Go runtime](phase-17-engine-audit.md) | 17.1 to 17.12 done (2026-11-25); what the audit left out is listed in the file |
| [Phase 18 — Inventory of every part, then one targeted audit per part](phase-18-parts-inventory.md) | 18.0 inventory (2026-11-25); 18.1 to 18.38 done (2026-11-25 to 28, in its journal), the acceptance run among them (18.15, 18.16) |
| [Phase 18 (suite) — Prompt and tools of the general agent](phase-18-prompt-and-tools-plan.md) | 18.39 to 18.44 done (2026-11-28). Of the [ten fixed tasks](../research/prompt-tasks.md), 1 to 5 and 8 measured three times; 6, 7, 9 and 10 still to run |
| [Phase 19 — The terminal client (`seshat-tui`)](phase-19-terminal-client.md) | 19.0 to 19.2 done (2026-11-26): the client converses in a terminal; 19.4 begun (the settings panel). Left: 19.3 (approvals and questions, refused until then), the rest of 19.4, 19.5 to 19.7 |
| [Phase 20 — Recall across conversations (the memory's search)](phase-20-recall.md) | 20.0 to 20.3 done (2026-11-26): the words of past conversations, French matching, meaning through an embedding model when one is set. 20.4 (links between memories) later |
| [Phase 22 — A GitHub workspace shared by the person and the agent](phase-22-github-workspace.md) | 22.0 to 22.1e done (2026-11-29): connect GitHub from Studio, the same connection serving the agent, read only; 22.2, 22.3 and 22.3b (the panel, reading) done with the owner 2026-12-01. Next: 22.4 |
| [Phase 23 — A sandbox that always works, and follows what the person allows](phase-23-sandbox.md) | confirmed 2026-11-28 (ADR 0020); 23.1 (repair a folder), 23.2 (prepared apart, commands side by side), 23.3 (the Windows boundary measured: the present identity stays), 23.4 (one list of places for the files and the commands), 23.5 (one command outside, on approval) and 23.6 (what runs later guarded, no trace once off) done; 23.6c (the typed keys sealed, since commands read the credential store) done; 23.7 (the tools of real projects made to work, or said) done; 23.8 (the standing check) done: it passes on Windows and on Linux; 23.8d (Linux commands keep their tools' caches in a folder of the sandbox's own; Cargo's fetches are said) done; 23.8b (on Linux, a refusal holds inside a folder commands write) done; 23.8e (on Linux, a command let out neither reads nor writes what is refused, and its tools work where it can have mounts of its own) done; 23.8l (on Windows, a command neither reads nor changes what is refused) done; 23.8m (on Windows, switched off, a project on a data volume stays usable) done; 23.8n (the agent's browser works with its panel closed, and its tab follows the conversation that browses) done; 23.8f (a confined command cannot take control of the app: the host's token off its command line, no DevTools port) done; 23.8g (the browser server's code run only once the person allows that code, in every mode) done; 23.8c (Linux's commands have the network) done; 23.8h (the host's browsers on pipes, so that no confined command drives one) done: on Windows a command still opens the processes of a browser's own sandbox, which read no refused folder; 23.8i (a browser's sign-in outlives its server's end: an MCP server is ended through its input before it is killed) done; 23.8j (the command line closes its browser as it stops, so that no temporary profile stays) done; 23.8k (Studio waits for its host to end before it quits) done; 23.9 (a reinforced profile with its own account, as a choice in Settings) begun: measured without an administrator (2026-11-30); the trial with a throwaway account waits for the owner; 23.12 (a permission the host asks for is drawn as a permission card, not in the panel of the model's questions) done 2026-12-01 with the owner; 23.11 (the programs of a prepared folder run as the person's) built 2026-12-01, waiting for the owner's trial on their own repository |
| [Phase 24 — What was found and left, set right before the GitHub panel](phase-24-clean-up.md) | begun 2026-11-30, asked by the owner: twelve steps on what was seen broken or never tried; the GitHub panel (22.2) comes after |
| [Phase 25 — The files of a conversation, as the person's editor shows them](phase-25-files.md) | rules agreed with the owner (2026-12-01), 25.1 to 25.6 done the same day (25.6: a command waits about a third as long for its changes): a Files panel beside the conversation, changes marked against the last commit as VS Code does, diffs unfolding in the chat. 25.1 (the host reads the changes) done 2026-12-01; 25.2 (the panel) done with the owner the same day; 25.3 (the chat) done with them; 25.4 (a command's changes) done with them. 25.5 (a project followed: empty at once, else proposed by the agent) done |
| [Phase 26 — The project board](phase-26-board.md) | design agreed 2026-12-01 (step 14.14, a kanban of a project's parts moved by the person and the agent); 26.1 (the host keeps a board, with its routes) done 2026-12-01, 26.2 (the Board tab) done with the owner the same day |
| [Phase 27 — Autonomy](phase-27-autonomy.md) | 27.1 to 27.4 done 2026-12-03/04 (the dangers recognized, the three modes, "Always for this folder", the Studio menu and the Full access switch), tried in the owner's window |
| [Phase 28 — The tasks panel when it is wanted](phase-28-tasks-panel.md) | agreed 2026-12-01: hidden but on the home and in a conversation, shown by the mouse on the "+"; 28.1 done with the owner 2026-12-01 |
| [Phase 29 — Teams of agents](phase-29-teams.md) | design proposed 2026-12-03 (roles, a mailbox, a team on the board, playbooks on `agent-graph`); 29.1 done, 29.2 (a role's session) done in the host and its routes, and fixed 2026-12-08 so that a turn in a role's session always runs as that role; 29.3 (the mailbox) and the wake-up queue and scheduled jobs for a role (29.3c) done in the host; the serve loop and the team memory (29.3b, store and tools) done; 29.4 (the team on the board) done 2026-12-10: cards held by roles, claims and blockers in the host, and the lead's prompt (every role told its team, a head the lead's method, 2026-12-10, tried with a real model the same day; what a woken role is refused or asks put to the person in the journal, with Studio's buttons, the same day), meetings (29.5, done 2026-12-11: the decision on the board, the report to the person, Studio's view, a real meeting), the playbook engine (29.6a; Studio's page and a real run 2026-12-11), a clone of its own for each role, refreshed and handed back by the host, with a real micro-VM trial of a bypassed role (29.7); the team's page to write to a team and follow it in Studio (29.3d, built 2026-12-08, tried with a real model 2026-12-09); a member's conversation is read there too (29.2); then the code workflow as a playbook (29.6b) |
| [Phase 30 — The crates in families, and the big ones split](phase-30-crate-families.md) | 30.1 to 30.4 done 2026-12-03; 30.5 (the host's modules in folders) done 2026-12-05; next 30.6 (the turn takes its tools from each family) and 30.7 (crates out of the host), design first |
| [Phase 31 — Environments: a place of its own for a session](phase-31-environments.md) | E0 to E8 done 2026-12-04, E9 mostly done, E10 begun (micro-VM place tried on a real `msb` on Windows, with an install that checks checksums a list of allowed hosts, on Windows and on Linux; a role in a bundled profile now works in a real micro-VM) (the decision, the types, today's places per session, profiles, the Docker place, the network policy, the shared files, the gate for full access); next the rest of E9 (the card's page in Studio) and E10 against a real `msb` |
| [Phase 32 — Analytics: data analysis as a Studio edition](phase-32-analytics.md) | begun 2026-12-19; decisions in the file; A1 to A7 done |
| [Phase 33 — Analytics inside Studio: a place of its own, with its own agent](phase-33-analytics-in-studio.md) | proposed 2026-12-21; decisions in the file; 33.1 (the place and its home page) first, open questions on what a data project is |

Side documents: [phase 14 inventory](phase-14-inventory.md) (the Go routes and where each goes),
[phase 14 gap](phase-14-host-gap.md) (the Go behaviour the host must redo), and
[Linux support](../linux-support.md) (the audit and ordered plan for 14.23).

The keys for real runs are in `private/`, which git ignores; `private/variables` lists their names without the values.
A ChatGPT sign-in is kept by `seshat-rs login` in `~/.seshat-rs/chatgpt.json`.
