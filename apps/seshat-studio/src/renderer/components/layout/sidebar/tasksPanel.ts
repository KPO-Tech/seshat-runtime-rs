// When the panel of tasks beside the rail is folded for the page the person is on (14.20, the frontend review): the panel lists
// conversations, so on any page but the home and a conversation it only takes room (28.1): the rail's "+" shows it there
// while the mouse is on it. Pure functions of the
// route and of the panel's state, so the rule is tested with no window and no store.

/** Whether a page folds the tasks panel: every one but the home, the Analytics home and a conversation, whose list it is. */
export function foldsTasksPanel(pathname: string): boolean {
  return pathname !== '/' && pathname !== '/analytics' && !pathname.startsWith('/conversation/')
}

/** What the panel's state is: whether it is folded, whether a page folded it, and the person's own choice. */
export type PanelState = { collapsed: boolean; foldedByPage: boolean; choice: boolean; compact: boolean }

/** A page that folds the panel was opened: folded, and remembered as the page's doing, the person's choice untouched. */
export function foldForPage(state: PanelState): PanelState {
  // Already folded (by the person, or by this page a moment ago: an effect may run twice): nothing changes.
  if (state.collapsed) return state
  return { ...state, collapsed: true, foldedByPage: true }
}

/**
 * A page that keeps the panel was opened: it comes back if a page folded it, to what the person chose (a compact window
 * keeps it folded, as it does). A panel the person opened or folded themselves on the page stays as they left it.
 */
export function restoreAfterPage(state: PanelState): PanelState {
  if (!state.foldedByPage) return state
  return { ...state, foldedByPage: false, collapsed: state.compact || state.choice }
}
