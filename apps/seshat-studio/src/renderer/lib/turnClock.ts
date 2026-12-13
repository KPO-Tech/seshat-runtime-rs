/**
 * How long each turn of each conversation worked, measured where the turn's running flag is set (the session store), not
 * where a header is drawn: a header is drawn late (when the turn has its first step), is not drawn at all while the person
 * looks at another conversation, and a virtual list unmounts it when it scrolls out of sight. The flag does not depend on any of
 * that, so a turn of an hour is an hour whatever was on screen.
 *
 * Memory only: a turn that was running when the window was reloaded has no start here, and its header falls back to the time
 * since it was drawn.
 */
const began = new Map<string, number>()
const finished = new Map<string, number>()

/** Called when the running flag of a conversation changes. */
export function turnRunningChanged(sessionId: string, running: boolean, now: number = Date.now()): void {
  if (running) {
    if (!began.has(sessionId)) began.set(sessionId, now)
    finished.delete(sessionId)
    return
  }
  const begin = began.get(sessionId)
  if (begin === undefined) return
  began.delete(sessionId)
  finished.set(sessionId, Math.max(1, Math.round((now - begin) / 1000)))
}

/** When the turn now running began (milliseconds since the epoch), if its start was seen. */
export function turnBegan(sessionId: string | undefined): number | undefined {
  return sessionId === undefined ? undefined : began.get(sessionId)
}

/** The seconds the last turn took, once, if it ended since the last call: the header of that turn keeps it. */
export function takeFinishedTurn(sessionId: string | undefined): number | undefined {
  if (sessionId === undefined) return undefined
  const seconds = finished.get(sessionId)
  finished.delete(sessionId)
  return seconds
}
