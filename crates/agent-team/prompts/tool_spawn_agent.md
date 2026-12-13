Launches a sub-agent in the background on a self-contained task while you carry on (the agent cannot see this conversation). Returns at once with a stable `agent_id` and the status `running`.

Then: `wait_agent` blocks until it finishes and returns its result; `send_agent_message` continues one that has finished, with its whole transcript kept; `close_agent` cancels one that runs too long or frees one you no longer need.

`type` is one of `general-purpose` (the default), `explore`, `plan`, `browse` (read-only research on external sources) or `verify`.
