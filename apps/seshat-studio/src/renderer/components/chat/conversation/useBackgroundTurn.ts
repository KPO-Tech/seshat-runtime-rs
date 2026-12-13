import { useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import type { Session } from '@renderer/api/types'
import { normalizeSessionMessages } from '@renderer/lib/chat'
import { useSessionStore } from '@renderer/stores/session'

// A turn belongs to the host, not to the page: when the page goes away (a closed window, a reload) the turn goes on and writes its
// work in the session. This follows such a turn from the session, which the page reads again every few seconds while it runs, so
// that the work shows as it is done and the end is seen (17.3). A turn this page started is followed by its own stream instead.

const POLL_MS = 3000

/** How long to wait before reading the session again, or null when no turn runs in the background. Pure, for the tests. */
export function nextPoll(running: boolean | undefined, streamingHere: boolean): number | null {
  return running && !streamingHere ? POLL_MS : null
}

/** Whether a turn runs on the host that this page does not stream: read when the conversation opens and while one runs. */
export function useBackgroundTurn(sessionId: string | undefined, streamingHere: boolean): boolean {
  const [running, setRunning] = useState(false)
  const updateSession = useSessionStore((state) => state.updateSession)
  // Whether the last read found a turn running, so that the read after its end is written too.
  const wasRunning = useRef(false)

  useEffect(() => {
    if (!sessionId || streamingHere) {
      setRunning(false)
      return
    }
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const read = async () => {
      try {
        const detail = await api.get<Session>(`/sessions/${sessionId}`)
        if (cancelled) return
        const delay = nextPoll(detail.running, false)
        setRunning(delay !== null)
        // The work the turn has written so far (and its end, when it ends): a read at each step while it runs, one at the end.
        if (detail.running || wasRunning.current) {
          updateSession(detail.session_id, {
            messages: normalizeSessionMessages(detail.messages ?? []),
            archivedMessages: normalizeSessionMessages(detail.archived_messages ?? [])
          })
        }
        // The turn this page followed has ended: say why, as a turn it streamed itself would.
        if (wasRunning.current && delay === null && detail.last_stop_reason) {
          useSessionStore.getState().updateAgentState(detail.session_id, { lastStopReason: detail.last_stop_reason })
        }
        wasRunning.current = delay !== null
        if (delay !== null) timer = setTimeout(() => void read(), delay)
      } catch {
        // the host may be restarting: try again in a moment
        if (!cancelled) timer = setTimeout(() => void read(), POLL_MS)
      }
    }
    void read()
    return () => {
      cancelled = true
      if (timer) clearTimeout(timer)
    }
  }, [sessionId, streamingHere, updateSession])

  return running
}
