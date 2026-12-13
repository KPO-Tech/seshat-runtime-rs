Leaves plan mode once the user has approved the plan you submitted with `submit_plan`, so that implementation can begin. The approval message tells you which case you are in: if the host already left plan mode for you, do not call this tool, just start implementing; if you get a plain approval while you are still in plan mode, call it, then begin.

Do not call it when you are not in plan mode; when you have not submitted a plan (unless the user told you to leave plan mode: they are then asked to confirm); when the plan is still under review (the tool refuses); or when the approval says plan mode was exited for you.

After leaving, implement the approved plan. If you keep a task list, create or refresh it so that the user can watch each step.
