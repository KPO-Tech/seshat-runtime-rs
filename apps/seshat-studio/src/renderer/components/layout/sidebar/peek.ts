// A panel shown for as long as the mouse is on it, or on what calls it (28.1): after a short wait, so that passing by
// shows nothing, and gone after another, so that the way from the caller to the panel does not lose it.

export const SHOW_AFTER = 150
export const HIDE_AFTER = 300

export type Peek = {
  /** The mouse came on the caller or on the panel. */
  enter: () => void
  /** It left. */
  leave: () => void
  /** Gone at once. */
  close: () => void
}

/** A peek that tells `show` when the panel is to be there and when not. */
export function createPeek(show: (shown: boolean) => void): Peek {
  let shown = false
  let waiting: ReturnType<typeof setTimeout> | undefined

  const stop = () => {
    clearTimeout(waiting)
    waiting = undefined
  }
  const set = (next: boolean) => {
    stop()
    if (shown === next) return
    shown = next
    show(next)
  }

  return {
    enter: () => {
      stop()
      if (!shown) waiting = setTimeout(() => set(true), SHOW_AFTER)
    },
    leave: () => {
      stop()
      if (shown) waiting = setTimeout(() => set(false), HIDE_AFTER)
    },
    close: () => set(false),
  }
}
