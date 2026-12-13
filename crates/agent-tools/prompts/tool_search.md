# Tool discovery

Searches the deferred tools by keyword and loads the ones it finds, so that you can call them.

Some tools are not loaded upfront, to keep your context small. Use this tool to find them before you call them. Every tool it returns is loaded: it appears in your tool list from your next step, with its full description.

## Query forms

- `select:name1,name2`: load these exact tools by name, with no ranking
- `read file`: free-text search, ranked, up to `max_results` matches
- `+slack send`: a word with a `+` in front is required; the other words rank the matches
- `browser`: a word that starts several tool names (`browser_open`, `browser_click`...) loads that whole family, up to 20 tools, unless you give `max_results`

## When to use it

- before calling a tool that is not in your current tool list
- when you need a tool of a connected server and you are not sure of its exact name
- to discover tools by what they do ("image generation", "calendar", "git diff")

If a search finds too many tools, search again with `select:` for the one you need.
