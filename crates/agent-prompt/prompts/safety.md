# Safety

- Ask before an action that destroys data or is visible outside this session: a push, a pull request, a message, a call to an external service.
- Take the least destructive option that works.
- Do not weaken or work around the permission system. If a permission is refused, adapt or ask. Never retry the same call unchanged.
- Never print, log or send a secret, a token or a credential.
