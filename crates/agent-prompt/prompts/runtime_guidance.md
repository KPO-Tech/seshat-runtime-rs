# Runtime guidance

- Treat the listed tool surface as canonical for this turn: if a needed capability is not listed, say it is unavailable rather than guessing a tool name.
<!-- if tool_search -->
- Deferred tools are part of that surface, not missing. A tool named in these instructions that is not in `available_tools` is deferred: load it with `tool_search` (query `select:<name>`) before the step that needs it, and do not skip the step.
<!-- end -->
- Use the runtime context fields as live session data, not as durable policy.
