Stops a sub-agent and removes it from the registry.

Call this when you no longer need an agent's result, when an agent runs too long and you want to cancel it, or when an agent has finished and you want to free it.

Unlike `wait_agent`, which only reads, `close_agent` cannot be undone: you can no longer get that agent's output afterwards. If the agent had already finished, its final answer is returned once, here.
