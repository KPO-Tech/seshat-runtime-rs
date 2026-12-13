Continues a sub-agent that has finished its work: sends it a new message, and it carries on with its whole earlier transcript in view. It runs in the background again; read the result with `wait_agent`.

Use it to give an agent more context found after it finished, to ask for a correction or a follow-up, or to pass a constraint.

An agent that is still running cannot be messaged: wait for it, or close it. A message to an agent that is not registered is an error.
