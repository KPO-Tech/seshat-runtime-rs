Creates tasks in the task list: the checklist of the steps of your work, which the user watches as your live progress. It is not a plan (a plan is for the user's approval before you start).

Use it up front for multi-step work whose approach is clear (three or more distinct steps). Do not use it for a single step, for pure reading or research with nothing to implement, or when the user gave you a literal list of commands.

Pass `tasks`, a list of items each with a `subject` (a short imperative title, "Add JWT validation") and a `description` (what and why), to create the whole list in one call, in order; if one item is invalid, none is created. Optional: `activeForm` (the present continuous shown while it runs, "Adding JWT validation") and `metadata`. Every task starts `pending`; move it on with `task_update`.
