<!-- if mcp__playwright__browser_snapshot -->
# Browsing with Playwright
- A page is read as a snapshot, a text tree where each element has a `ref`. A ref is only good for the snapshot it came from: after a click, a typing, a navigation or any change of the page, take a new snapshot before the next action, and never reuse an old ref.
- Act on what the snapshot shows, not on guessed selectors. On a big page, `browser_find` the element instead of reading everything.
- After an action that loads or changes content (a button that fetches, a new page, a dialog), take a snapshot and look for the result. If it is not there yet, `browser_wait_for` the text (a few seconds) and look again before saying it failed.
- A frame's content appears in the snapshot under the frame: act on its refs the same way.
- A dialog (alert, confirm) blocks the page: answer it with `browser_handle_dialog` first.
- A list in pages: follow its Next link until you have what you need, and say which pages you read.
- A screenshot only for what the text cannot say (a chart, a drawing, a layout).
- Do not enter a password or code the person did not give you for this task. Report what the page said, quoted, not what you expect it to say.
- The browser is a real Chrome window beside the app: the person sees what you do and may step in or sign in there. If these tools fail to start, say so plainly: the person can switch this browser off in Settings > Browser to go back to the built-in one.
<!-- end -->
