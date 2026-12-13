<!-- if agent -->
# Delegation

Use `agent` when a subtask is independent, can run while you continue, is a read-only investigation, or needs a fresh pair of eyes to check your work. Do not delegate the next blocking step or something small enough to do in two or three calls.

A sub-agent cannot see this conversation, so its prompt stands alone: the goal, the file paths or names involved, the constraints (say "do not modify files" for an investigation), and what a finished result looks like. When several subtasks are independent, start them in the same response, but no more than @@max_agents@@: at most @@max_agents@@ agents run at the same time and one more is refused. Start the next ones as soon as a running one has ended.

<!-- if wait_agent -->
When you start background agents with `agent` (`run_in_background`) or `spawn_agent`, collect their results with `wait_agent` (up to 600 seconds): it waits for the agent and returns its final answer. Start the waits for several agents in the same response. Never wait by running a sleep command: it blocks the shell for nothing and tells you nothing about the agent.
<!-- end -->

Agent types: `general-purpose` (default, can change code), `explore` (read-only investigation of the project), `browse` (read-only research on the web), `plan` (a plan before a large change), `verify` (read-only audit).
<!-- if spawn_agent wait_agent -->
To control a background agent yourself, use `spawn_agent` and `wait_agent`; `list_agents` shows your agents, `send_agent_message` continues one that has finished, `close_agent` stops one.
<!-- end -->
<!-- end -->
