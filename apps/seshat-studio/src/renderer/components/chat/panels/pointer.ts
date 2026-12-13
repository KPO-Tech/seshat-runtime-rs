// What the panel needs to turn the person's mouse over the page's picture into the pointer of the page itself.

/** The cursors the panel draws when the page asks for one: others (an image, a custom one) fall back to the arrow. */
const CURSORS = new Set([
  'default',
  'pointer',
  'text',
  'vertical-text',
  'crosshair',
  'move',
  'not-allowed',
  'no-drop',
  'grab',
  'grabbing',
  'wait',
  'progress',
  'help',
  'copy',
  'alias',
  'cell',
  'context-menu',
  'all-scroll',
  'zoom-in',
  'zoom-out',
  'ew-resize',
  'ns-resize',
  'nesw-resize',
  'nwse-resize',
  'col-resize',
  'row-resize'
])

/** The CSS cursor the page asked for, when the panel can draw it; the arrow otherwise. */
export function safeCursor(asked: string | undefined | null): string {
  const first = (asked ?? '').split(',').pop()?.trim().toLowerCase() ?? ''
  return CURSORS.has(first) ? first : 'default'
}

/** How far apart (in picture pixels) and how soon two presses make a double click. */
const SERIES = { ms: 450, pixels: 6 }

export type Press = { at: number; x: number; y: number; count: number }

/** Which click of a series a press is: 1, then 2 (selects a word), then 3 (a line), by the time and place of the last. */
export function nextPress(last: Press | null, now: number, x: number, y: number): Press {
  const close = last !== null && now - last.at <= SERIES.ms && Math.abs(x - last.x) <= SERIES.pixels && Math.abs(y - last.y) <= SERIES.pixels
  return { at: now, x, y, count: close ? Math.min(3, last.count + 1) : 1 }
}

/** The mask of buttons a drag holds, as the host takes it: 1 left, 2 right, 4 middle (a button is 0 left, 1 middle, 2 right). */
export function heldMask(button: number): number {
  return button === 2 ? 2 : button === 1 ? 4 : 1
}

/** The button the host knows (0, 1 or 2) for a mouse button number. */
export function hostButton(button: number): number {
  return button === 1 || button === 2 ? button : 0
}
