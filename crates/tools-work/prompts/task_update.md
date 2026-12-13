Updates a task: its status, its details or its dependencies. The user watches the list as your live progress, and it only moves when you call this tool.

Mark a task `in_progress` right before you start it, and `completed` only when the work is done and checked (partial work stays `in_progress`). Do it after each step, before the next one, not all at the end; never mark a task completed while another step of the work is pending.

Status: `pending`, `in_progress`, `completed`, or `deleted` (no longer needed: the task and the links to it are removed). Go back from `in_progress` to `pending` when you are blocked and switch to another task.

To change several tasks in one call, pass `updates`: a list of items, each with a `taskId` and the fields to change, applied in order (the usual use: finish one task and start the next together). A task that cannot be updated is reported and the next ones still run.

Other fields: `subject`, `description`, `activeForm` (the text); `owner`; `metadata` (keys to merge; a `null` value deletes the key); `addBlocks` (ids of tasks this one must complete first) and `addBlockedBy` (ids of tasks that must complete before this one can start).
