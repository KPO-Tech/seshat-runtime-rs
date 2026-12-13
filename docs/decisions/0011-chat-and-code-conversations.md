# 0011 — Two kinds of conversation in Studio: the chat assistant by default, code in a project

- **Status:** proposed (2026-11-20, by the owner). It is written down now and built **after** the code mode is
  finished: the owner's order, since the chat assistant is then mostly the code mode with parts of the system prompt
  and some tools taken away.
- **Applies to:** `crates/seshat-host` (a conversation's kind, the agent preset of the chat assistant, the permission
  mode of a preset), `apps/seshat-studio` (the choice on the home page, the code mode requiring a project), and a
  later step of phase 14 (14.12).
- **Follows:** ADR 0010 (the sandbox, on by default), 14.5 (agent presets), 14.9f6 (the sandbox in Studio).

## Context

Every conversation of Studio today is one kind: the agent with all its tools (files, shells, git, the browser, plan
mode, questions to the person, sub-agents), in the `ask` mode by default, in a project's folder or in a folder of its
own. That is right for working on code, and too much for everyday use: a person who wants an answer, a document, a
chart or a page does not need git or plan mode, and should not be asked to approve each step, while the commands the
assistant runs must not harm their machine.

## Decision

1. **Two kinds of conversation.** The kind is chosen when the conversation starts and kept with it; changing tools in
   the middle of a conversation would make its history hard to read.
   - **Chat** (the default on the home page): the everyday assistant, like ChatGPT. It works in the conversation's
     own folder; the files it makes are artifacts shown in the conversation.
   - **Code**: needs a project (a folder created or opened); it is what Studio does today. Specialised coding agents
     come later as more presets of this kind.
2. **The chat assistant is an agent preset** (14.5's `AgentPreset`: its prompt, the tools it may and may not use, its
   limits), not a separate code path, so that a preset given by Seshat's cloud can replace it later without changing
   the host.
3. **Its tools.** It keeps its folder's files, the shells and running code (in the sandbox), web search, `web_fetch`,
   the browser and its panel, tasks (without going through `submit_plan`), skills, connectors and MCP servers, and
   artifacts. It does not get the git tools, `ask_user_question` (it asks in its answer), plan mode
   (`enter_plan_mode`, `submit_plan`, `exit_plan_mode`) and, at first, sub-agents. Others may be taken away as they
   are reviewed.
4. **The `auto` mode, because it is sandboxed.** The chat assistant runs in `auto` by default, and that is allowed
   only because its commands are confined: when the sandbox is not running (no sidecar, a failed start, a system the
   sandbox does not support yet), its commands are **refused**, never run on the machine. The person may change the
   mode of a chat conversation; they cannot take its sandbox away.
5. **Its look.** "Condense turns" is on by default in a chat conversation. Generative UI, image generation and
   embedded videos (YouTube) are the chat assistant's own later steps.
6. **The code mode** keeps every tool and the `ask` mode by default, since it works on the person's real files.

## Consequences

- A preset's `permission_mode`, stored but not applied today, must be applied (the request's mode still wins when
  the person sets one).
- The host records a conversation's kind; Studio's home page offers the choice; the code mode asks for a project
  before the first message.
- The chat assistant's system prompt is the code mode's with the parts about git, plans, questions and sub-agents
  left out: the code mode is finished first so that this is a matter of removing, not writing.
- Open, to settle when the step is planned: whether the conversations of today that have no project become chat
  conversations (proposed: yes), and whether the chat assistant gets sub-agents later.
