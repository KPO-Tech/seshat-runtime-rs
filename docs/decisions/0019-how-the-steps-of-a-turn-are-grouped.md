# 0019 — How the steps of a turn are grouped

- **Status:** accepted (2026-11-28, by the owner, after a proposal with three levels of detail). To be confirmed by use.
- **Changed** the same day, after use ([14.24](../roadmap/phase-14-host.md), by the owner): rules 6 and 7 below no longer
  hold as written. A run is folded while it works and after, its line showing the step at work, and a failure does not
  open it. With no choice made the level is Standard, in a project too, and "Automatic" left the setting.
- **Applies to:** `apps/seshat-studio` (`components/chat/tools/families.ts`, `messages/runGrouping.ts`, `messages/ToolRunGroup.tsx`,
  `lib/stepDetail.ts`, `lib/condenseTurns.ts`).

## Context

A turn of the agent is a long list: a thought, a call, another call, a thought... Web searches and page fetches were never grouped (their
tools opt out), a `Wait agent-3` was a line of its own, memory look-ups were three lines, and a thought cut every group. The reader
wants the turn short, the details one click away, and the amount of detail to be theirs.

## Decision

1. **A run** is the steps between two things the agent says: thoughts and calls, in order. A thought never ends a run.
2. **Families**, not categories, say what a step was: Memory, Web, Browser, Files, Commands, Agents, Other (an MCP or unclassified tool
   keeps its own name). `families.ts` is the one place that maps a tool to its family.
3. **Agents are one line each** (their card). Waiting for an agent, listing the agents and closing one are controls: they draw no
   line, their agent says it all. A failed control stays visible, and counts as a failure.
4. **A run's header** draws one chip per family with its count (an agent counts once), a red chip with the number of failures, and the
   number of thoughts. At most four family chips fit: the rest is a `+N` chip (a family with a failure is never hidden).
5. **Opened**, a run shows one line per segment of consecutive steps of a family ("Web · 3 searches, 7 pages"), and each line opens into
   the calls. A run of a single call is that call.
6. **A run opens by itself** while it runs (the segment at work open), and when it **ends on a failure with nothing after it**: the
   last call failed, whatever thoughts or waits follow. A failure the agent got over (a retry, another source) does not open it.
7. **Three levels of detail** are the person's: Compact (a line of text per run), Standard (chips, a line per family on click),
   Detailed (the run open with every call). Automatic is Standard in the Home chat and Detailed in a project, like "Condense turns"
   (on in the Home chat, the person's choice in a project).
8. **What the agent says between runs stays visible** at every level. Decisions stay in place: a request for approval, a plan, a
   presented file, a question.

## Consequences

- The Home chat reads as the answer with one chip line per piece of work; a project keeps the full trace.
- A new tool joins a family by name in `families.ts`; one that is missing is "Other" and still works.
- Durations and token counts per run are not in the header yet.

## Alternatives considered

- **A sentence in the header** ("searched, ran 6 agents") instead of chips: shorter, harder to scan.
- **One line per agent grouped under "Agents 6"**: tidier, but an agent's failure would hide in a group.
- **Folding what the agent says too** at the Compact level: the most compact, but it removes the thread of the turn.
