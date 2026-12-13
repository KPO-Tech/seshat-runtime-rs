import { useCallback, useEffect, useState } from 'react'
import { apiBase } from '@renderer/api/backend'
import { api, currentToken } from '@renderer/api/client'

/** One page of the conversation's browser, and whether it is fetching a document. */
export type LivePage = { id: string; url: string; title: string; loading: boolean }

/** The conversation's pages, the one the agent acts on (whose frames are shown), and whether the person took them over. */
export type LiveView = { pages: LivePage[]; active: string | null; person: boolean }

/** A picture of the active page: a JPEG in base64, and the page's size in CSS pixels (the unit of a click). */
export type LiveFrame = { data: string; width: number; height: number }

/** What the person does in the page, as the host takes it (`POST /sessions/{id}/browser/input`). */
export type PersonInput =
  | { type: 'click'; x: number; y: number }
  | { type: 'wheel'; x: number; y: number; dx: number; dy: number }
  | { type: 'pointer'; phase: 'down' | 'move' | 'up'; x: number; y: number; button?: number; count?: number; held?: number }
  | { type: 'copy' }
  | { type: 'key'; key: string }
  | { type: 'text'; text: string }
  | { type: 'navigate'; url: string }
  | { type: 'open'; url: string }
  | { type: 'new_page' }
  | { type: 'close'; page_id: string }
  | { type: 'back' }
  | { type: 'forward' }
  | { type: 'reload' }
  | { type: 'select'; page_id: string }
  | { type: 'viewport'; width: number; height: number }

/** What the host answers to an input that has something to say: what is under the pointer, or the selected text. */
export type InputReply = { cursor?: string; link?: string | null; selection?: string }

/** How long to wait before reading the stream again after it broke. */
const RETRY_MS = 2000

/** Reads `GET /sessions/{id}/browser/live` until `signal` ends it, calling back for each event. */
async function readLive(sessionId: string, signal: AbortSignal, onView: (view: LiveView) => void, onFrame: (frame: LiveFrame) => void) {
  const token = currentToken()
  const res = await fetch(`${apiBase()}/sessions/${encodeURIComponent(sessionId)}/browser/live`, {
    headers: { Accept: 'text/event-stream', ...(token ? { Authorization: `Bearer ${token}` } : {}) },
    signal
  })
  if (!res.ok || !res.body) throw new Error(`HTTP ${res.status}`)
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  let name = ''
  let data = ''
  for (;;) {
    const { done, value } = await reader.read()
    if (done) return
    buffer += decoder.decode(value, { stream: true })
    const lines = buffer.split('\n')
    buffer = lines.pop() ?? ''
    for (const line of lines) {
      if (line.startsWith('event: ')) name = line.slice(7).trim()
      else if (line.startsWith('data: ')) data += line.slice(6)
      else if (line === '') {
        if (data) {
          try {
            const payload: unknown = JSON.parse(data)
            if (name === 'view') onView(payload as LiveView)
            else if (name === 'frame') onFrame(payload as LiveFrame)
          } catch {
            // A broken event is skipped; the next one draws again.
          }
        }
        name = ''
        data = ''
      }
    }
  }
}

/** The live view of a conversation's browser on the host (14.10b3): its pages and the active one's last frame, read
 * again after a break, and a way to send the person's input (a new tab and a closed one since 14.9d4h). */
export function useLiveBrowser(sessionId: string | null) {
  const [view, setView] = useState<LiveView>({ pages: [], active: null, person: false })
  const [frame, setFrame] = useState<LiveFrame | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!sessionId) return
    const controller = new AbortController()
    let retry: number | undefined
    const read = () => {
      void readLive(sessionId, controller.signal, (next) => {
        setView(next)
        if (!next.active) setFrame(null)
      }, setFrame)
        .catch(() => undefined)
        .finally(() => {
          if (!controller.signal.aborted) retry = window.setTimeout(read, RETRY_MS)
        })
    }
    read()
    return () => {
      controller.abort()
      window.clearTimeout(retry)
    }
  }, [sessionId])

  // `quiet` is for what the person does without meaning to ask for anything (the pointer moving over the page): a refusal
  // there (the agent is using the page) is not worth an error line.
  const send = useCallback(
    async (input: PersonInput, options?: { quiet?: boolean }): Promise<InputReply | undefined> => {
      if (!sessionId) return undefined
      try {
        const reply = await api.post<InputReply | undefined>(`/sessions/${encodeURIComponent(sessionId)}/browser/input`, input)
        if (!options?.quiet) setError(null)
        return reply && typeof reply === 'object' ? reply : undefined
      } catch (err) {
        if (!options?.quiet) setError(err instanceof Error && err.message ? err.message : String(err))
        return undefined
      }
    },
    [sessionId]
  )

  return { view, frame, error, send }
}

/** The keys the panel sends by name (the others type text). */
export const NAMED_KEYS = new Set(['Enter', 'Tab', 'Escape', 'Backspace', 'Delete', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End'])
