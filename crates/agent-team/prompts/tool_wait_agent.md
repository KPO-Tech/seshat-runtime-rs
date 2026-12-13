Waits for an agent started in the background to finish, then returns its result.

Use the `agent_id` that `spawn_agent` returned, or that `agent` returned when it ran with `run_in_background`. `timeout_seconds` (default 300, at most 600) caps the wait; when it runs out the agent is still running and you can wait again. If the agent is already done, this returns at once.

The result says how the agent ended (finished, failed, cancelled or stopped by a limit), how many turns it took, how long it ran, and its final answer. Never wait by running a sleep command: it blocks for nothing.
