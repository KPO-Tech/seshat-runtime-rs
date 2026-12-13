Puts a plan in front of the user for review and approval before you start; it works in any mode, plan mode or not. The plan is shown as a document: write it so that someone who is not an expert can follow it.

Call it when a choice belongs to the user and is cheaper to settle first (several defensible designs, work that is hard to undo, no clear definition of "done"), when the user asked to validate the plan, when your plan is ready, and again to revise it after feedback. Never write a plan as plain text and ask "do you approve?": the user has no button to answer that. Send it with this tool.

Parameters: `slug` (required: a short kebab-case identifier, the base of the file name, for example `refactor-auth-flow`), `content` (required: the full plan in markdown) and `plan_id` (optional: the plan to revise after feedback, so that this becomes a new version of it).

The plan holds: the context and why this approach; the trade-offs you weighed; numbered, concrete steps (each can become a task: not "update the code" but what changes and why); the files created, modified or deleted; the risks and how you will validate the result.

Then stop and wait for the answer: do not start before the approval. On feedback, revise the plan and submit it again. On approval, follow the approval message; if plan mode was on and the message does not say it was exited for you, call `exit_plan_mode` before you start.
