# 0005 — seshat-code's screen: a pure view model and the SeshatOS design tokens

- **Status:** accepted
- **Date:** 2026-11-14

## Context

[ADR 0004](0004-seshat-code-first-app.md) opened a window on GPUI with `gpui-kit` and step 12.3 drew it. The
window works, but everything lives in one file: the conversation model, the tool rows, the approvals, the session
list and the layout. It also reaches into the engine for what it draws (`seshat_agent::Stop`,
`seshat_core::{Role, Usage, ToolUseId}`) and serialises JSON while painting. Two consequences follow.

1. Nothing the window decides can be tested: the repository's own rule is that "what only a window shows is checked
   by hand", so the conversation rules (a stream appending to the right answer, a tool result finding its call, an
   approval answered once, a turn ending with its cost) have no test at all.
2. The window looks like `gpui-kit`'s default catalogue. Step 12.3b asks for the opposite: the Seshat identity, the
   quiet dense desktop workspace the product already uses.

The identity exists and is written down, outside this repository: `SeshatOS/seshat-desktop` holds the design tokens
(`src/renderer/styles/tailwind.css`), the size scale (`base.css`) and the appearance preferences
(`src/renderer/lib/appearance.ts`), plus the rules its own `AGENTS.md` states ("quiet desktop workspace: dense,
calm, readable, precise"). Nothing of that is a component library to copy; it is a vocabulary of colours, sizes and
spacing.

`references/ui/orbit` (a GPUI app) shows how far a GPUI surface can be taken, and how much it costs: its design system is
roughly ten thousand lines of tokens, states and motion. Its architecture is worth reading; its identity is not
ours.

## Options

1. **Leave the window as it is and restyle it in place.** Fastest to look different, and it keeps the one-file
   window, the engine types in the paint path and the hand-checked conversation rules.
2. **Port the design tokens, keep the logic where it is.** The window gets the right colours and the right sizes,
   and the conversation rules stay untested and entangled with GPUI.
3. **Split the screen from the window, and port the tokens.** The conversation state becomes plain data that can
   be tested without a display; the window only paints it and turns gestures into commands; the tokens come from
   SeshatOS rather than from `gpui-kit`'s defaults.
4. **Move the app to a web surface (Tauri, React) where the design system already exists.** Rejected in the
   analysis that preceded this ADR: it reintroduces a bridge between the window and an in-process Rust engine, three
   web views that change without us, and a Node toolchain in `cargo xtask check`. The reason to leave the web view
   (see Cap's migration) is the reason not to enter it.

## Decision

1. **`seshat-code` keeps three layers, with one-way dependencies.**

   ```text
   controller   engine -> Update, Command -> engine      (exists, unchanged)
   viewmodel    Update -> Screen, gestures -> Command    pure, no GPUI, tested
   ui           Screen -> elements, gestures -> Command  GPUI only, decides nothing
   ```

   `viewmodel` may name engine types (`SessionId`, `Approval`, `Usage`) because it is the model layer; `ui` may not
   name any of them. The window (`window.rs`) is the shell: it opens the window, pumps the updates through
   `Screen::apply`, applies the `ListState` diff, and paints.

2. **The palette and the scale are SeshatOS's, not `gpui-kit`'s.** `ui/theme` holds three things: `palette` (semantic
   roles, dark and light, from `tailwind.css`), `tokens` (space, type, icon and radius scales from `base.css`) and
   `appearance` (the named steps of `appearance.ts`: text size, spacing, content width, zoom). One function applies
   them to the global `gpui-kit` theme at start-up, so every stock component inherits the identity without being
   edited. Dark is the default, as in SeshatOS; the light palette ships defined and tested, and gets its switch in
   12.3b.4.

3. **The UI never talks to `gpui-kit` directly.** `ui/kit.rs` re-exports what the app uses, so pinning, patching or
   replacing the component library stays a change in one file.

4. **`ui` stays a module, not a crate.** A crate is created when it has its own contract and a second consumer
   (`AGENTS.md`); promoting `ui` to `crates/seshat-ui` happens the day another app needs it, and moves the code
   unchanged. Until then the boundary is held by review, and 12.3b.3 adds a `xtask` rule that `ui` never imports
   `seshat_agent` or `seshat_core`.

5. **The design is not invented here.** Colours, sizes and the appearance steps are ported values; `docs/provenance.md`
   gets a row for each ported file, and a change to a token happens in SeshatOS first when both apps share it.

## Consequences

- The conversation rules are covered by `cargo test`, with no window and no GPU: appending, tool results, approvals,
  refusals, failures, session load and the turn summary. The window keeps only what it can do alone (focus, scroll,
  `ListState` diffing).
- `window.rs` shrinks and can be split per surface (conversation, composer, approvals, sidebar) in 12.3b.3 without
  moving logic again.
- The window changes appearance as soon as the theme is applied (font size 13, the warm dark surfaces, the orange
  accent). That is 12.3b.2, and it is checked by the owner on a capture.
- Two known gaps are written down rather than hidden: the muted text colour (`#918a82` on `#2f2e34`) is below AA for
  small text, and the light palette is cool (`#fbfcfd`, `#0c182e`) while the brand kit asks for a warm off-white.
  Both are settled in 12.3b.4, in SeshatOS first.
- `seshat-code` does not become a copy of SeshatOS: no documents, artifacts, browser or computer panels come with
  the tokens. A future Rust host for SeshatOS is a separate decision, taken on the protocol and on those surfaces,
  not on this design system.
