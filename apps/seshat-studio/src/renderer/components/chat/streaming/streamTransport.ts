import { apiBase } from '@renderer/api/backend'
import type { StreamEvent } from '@renderer/api/types'
import type { DonePayload, RuntimeEventPayload, SessionTitledPayload } from './runtimeTypes'

/** A failed stream: whether sending again may work, and the kind the backend named (see streamErrors.ts). */
export type RetryableError = Error & { retryable?: boolean; errorKind?: string }

function makeRetryableError(message: string, retryable: boolean, errorKind?: string): RetryableError {
  const error: RetryableError = new Error(message)
  error.retryable = retryable
  error.errorKind = errorKind
  return error
}

export async function consumeBrowserStream(
  body: Record<string, unknown>,
  token: string | null,
  signal: AbortSignal,
  onDone: (payload: DonePayload) => void,
  onRuntime: (payload: RuntimeEventPayload) => void,
  onChunk: (payload: StreamEvent) => void,
  onSessionTitled: (payload: SessionTitledPayload) => void,
  onKeepAlive?: () => void,
  // A turn by default; a workflow's run streams the same frames from its own address (14.20e1).
  path = '/query/stream',
) {
  // The host's address as the window gives it (a free port in Seshat Studio, VITE_BACKEND in the browser): never a fixed one.
  const res = await fetch(`${apiBase()}${path}`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Accept: 'text/event-stream',
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    signal,
    body: JSON.stringify(body),
  })

  if (!res.ok) {
    const errText = await res.text().catch(() => res.statusText)
    let msg = errText || `HTTP ${res.status}`
    try {
      msg = (JSON.parse(errText) as { error?: string }).error ?? msg
    } catch {
      // noop
    }
    throw new Error(msg)
  }

  const SSE_SUPPORTED_VERSION = '1'
  const sseVersion = res.headers.get('X-SSE-Version')
  if (sseVersion && sseVersion !== SSE_SUPPORTED_VERSION) {
    throw new Error(`Unsupported SSE protocol version: expected ${SSE_SUPPORTED_VERSION}, got ${sseVersion}`)
  }

  const reader = res.body?.getReader()
  if (!reader) throw new Error('No response body')

  const dec = new TextDecoder()
  let buf = ''
  let eventName = ''

  try {
    outer: while (true) {
      const { done, value } = await reader.read()
      if (done) break

      buf += dec.decode(value, { stream: true })
      const lines = buf.split('\n')
      buf = lines.pop() ?? ''

      for (const line of lines) {
        if (line.startsWith('event: ')) {
          eventName = line.slice(7).trim()
          continue
        }
        // A comment line: the host says it is still there.
        if (line.startsWith(':')) {
          onKeepAlive?.()
          continue
        }
        if (line === '') {
          eventName = ''
          continue
        }
        if (!line.startsWith('data: ')) continue

        const raw = line.slice(6).trim()
        let parsed: Record<string, unknown>
        try {
          parsed = JSON.parse(raw) as Record<string, unknown>
        } catch {
          continue
        }

        if (eventName === 'error') {
          throw makeRetryableError((parsed.error as string) || 'Streaming error', false, parsed.error_kind as string | undefined)
        }

        if (eventName === 'done') {
          onDone(parsed as DonePayload)
          break outer
        }

        if (eventName === 'session_titled') {
          onSessionTitled(parsed as SessionTitledPayload)
          continue
        }

        if (eventName === 'runtime') {
          onRuntime(parsed as RuntimeEventPayload)
          continue
        }

        onChunk(parsed as StreamEvent)
      }
    }
  } finally {
    try {
      reader.releaseLock()
    } catch {
      // noop
    }
  }
}
