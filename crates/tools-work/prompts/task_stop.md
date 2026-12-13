Removes a task from the task list, and the links to it, because it is no longer relevant: a step that does not apply any more, a duplicate, work the user dropped.

It is the same as setting the status of the task to `deleted` with `task_update`. It does not stop a command or an agent that runs in the background: use `job_kill` or `close_agent` for those.
