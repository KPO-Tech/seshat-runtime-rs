import { useEffect, useState } from 'react'
import { turnBegan } from '@renderer/lib/turnClock'
import { useUIStore } from '@renderer/stores/ui'

/**
 * Seconds a turn took, shown on its "Worked for ..." header. Nothing in the
 * backend stamps a turn, so the time is measured here while it runs and kept
 * under a key that a reload does not change.
 *
 * The measurement lives outside the component on purpose: the header moves from
 * one row to the next as the turn adds steps, and a timer owned by the row would
 * start over at every step.
 */
const startedAt = new Map<string, number>()

export function useTurnDuration(key: string, live: boolean, sessionId?: string): number | null {
  const stored = useUIStore((state) => state.turnDurations[key])
  const setDuration = useUIStore((state) => state.setTurnDuration)
  const [now, setNow] = useState(() => Date.now())

  useEffect(() => {
    if (!live) {
      // The turn is over. Its time was measured by the clock of its conversation (turnClock) and is written by the message
      // list; this is only for a turn that clock never saw start (the window was reloaded while it ran).
      const begin = startedAt.get(key)
      if (begin !== undefined) {
        if (useUIStore.getState().turnDurations[key] === undefined) {
          setDuration(key, Math.max(1, Math.round((Date.now() - begin) / 1000)))
        }
        startedAt.delete(key)
      }
      return
    }
    if (!startedAt.has(key)) startedAt.set(key, Date.now())
    const tick = () => setNow(Date.now())
    tick()
    const timer = window.setInterval(tick, 1000)
    return () => window.clearInterval(timer)
  }, [live, key, setDuration])

  if (!live) return stored ?? null
  // From the start of the turn, not from the moment this header was drawn.
  const begin = turnBegan(sessionId) ?? startedAt.get(key)
  return begin === undefined ? 0 : Math.max(0, Math.floor((now - begin) / 1000))
}
