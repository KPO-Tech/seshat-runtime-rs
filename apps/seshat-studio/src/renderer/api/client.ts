import { i18n } from '@renderer/i18n'
import { apiBase, backendToken } from '@renderer/api/backend'
import { useAuthStore } from '@renderer/stores/auth'


type RequestOptions = {
  method?: string
  body?: unknown
  signal?: AbortSignal
  headers?: Record<string, string>
}

/** The token of the session, or the one the shell gave the page before there is a session. */
export function currentToken(): string | null {
  return useAuthStore.getState().token ?? backendToken()
}

// The messages the backend writes in English (api.writeJSONError) that a person may meet, told in the language of the app. The others are
// for the developer who made the request (a missing field, an unknown route): they stay as the backend wrote them.
const KNOWN_MESSAGES: Record<string, string> = {
  unauthorized: 'errors:api.signInRequired',
  'authentication required': 'errors:api.signInRequired',
  'this device is not connected to an organization server': 'errors:api.notConnected',
  'request body too large (max 4 MB)': 'errors:api.tooLarge',
  'rate limit exceeded': 'errors:api.rateLimit',
  'your organization does not allow modifying settings on this device': 'errors:api.settingsLocked',
  'no such analysis: it may have expired, analyse the folder again': 'errors:api.analysisExpired',
  'prompt exceeds maximum length (128 KiB)': 'errors:api.promptTooLong',
  'not found': 'errors:api.notFound',
  'file not found': 'errors:api.fileNotFound',
  'connector account not found': 'errors:api.accountNotFound',
  "a card's title cannot be empty": 'errors:api.cardTitleEmpty',
  "a card's link is an http or https address": 'errors:api.cardLink',
  'failed to read uploaded file': 'errors:api.uploadUnreadable'
}

/** The message of the backend in the language of the app when it is one a person may meet, as it came otherwise. */
export function localizeApiMessage(message: string): string {
  const key = KNOWN_MESSAGES[message.trim().toLowerCase()]
  return key && i18n.isInitialized ? i18n.t(key) : message
}

function sessionExpiredMessage(): string {
  return i18n.isInitialized ? i18n.t('errors:api.sessionExpired') : 'Session expired. Sign in again.'
}

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string
  ) {
    super(localizeApiMessage(message))
    this.name = 'ApiError'
  }
}

function extractErrorMessage(text: string, status: number): string {
  if (status === 401) return sessionExpiredMessage()
  try {
    const json = JSON.parse(text)
    // seshat-server's standard error shape is {"error":{"message":"..."}}
    // (see api.writeJSONError) - json.error is an object here, not a
    // string, so it must be unwrapped one level or every server-side error
    // renders as the literal text "[object Object]".
    if (json.error && typeof json.error === 'object') return json.error.message ?? text
    return json.error ?? json.message ?? text
  } catch {
    return text || `HTTP ${status}`
  }
}

async function request<T>(path: string, opts: RequestOptions = {}): Promise<T> {
  const token = currentToken()
  const res = await fetch(`${apiBase()}${path}`, {
    method: opts.method ?? 'GET',
    headers: {
      'Content-Type': 'application/json',
      ...opts.headers,
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
    signal: opts.signal,
  })

  if (!res.ok) {
    const text = await res.text().catch(() => res.statusText)
    if (res.status === 401) {
      useAuthStore.getState().logout()
    }
    throw new ApiError(res.status, extractErrorMessage(text, res.status))
  }

  if (res.status === 204) return undefined as T
  return res.json()
}

export const api = {
  get: <T>(path: string, signal?: AbortSignal) => request<T>(path, { signal }),
  post: <T>(path: string, body?: unknown, headers?: Record<string, string>) => request<T>(path, { method: 'POST', body, headers }),
  put: <T>(path: string, body?: unknown) => request<T>(path, { method: 'PUT', body }),
  patch: <T>(path: string, body?: unknown) => request<T>(path, { method: 'PATCH', body }),
  delete: <T>(path: string, body?: unknown) => request<T>(path, { method: 'DELETE', body }),
  // A body read as text, not JSON (the memories' Markdown export, 14.18e2).
  getText: async (path: string): Promise<string> => {
    const token = currentToken()
    const res = await fetch(`${apiBase()}${path}`, { headers: token ? { Authorization: `Bearer ${token}` } : {} })
    if (!res.ok) {
      const text = await res.text().catch(() => res.statusText)
      throw new ApiError(res.status, extractErrorMessage(text, res.status))
    }
    return res.text()
  },
  upload: async <T>(path: string, formData: FormData): Promise<T> => {
    const token = currentToken()
    const res = await fetch(`${apiBase()}${path}`, {
      method: 'POST',
      headers: token ? { Authorization: `Bearer ${token}` } : {},
      body: formData,
    })
    if (!res.ok) {
      const text = await res.text().catch(() => res.statusText)
      throw new ApiError(res.status, extractErrorMessage(text, res.status))
    }
    if (res.status === 204) return undefined as T
    return res.json()
  },
  // Fetches a binary resource (e.g. an uploaded file's original bytes) as a
  // data: URL, for rehydrating attachment previews whose original blob:/data:
  // URL (created client-side at attach time) no longer exists - e.g. after an
  // app restart, when only the server-persisted file bytes survive.
  getFileDataURL: async (path: string): Promise<string> => {
    const token = currentToken()
    const res = await fetch(`${apiBase()}${path}`, {
      headers: token ? { Authorization: `Bearer ${token}` } : {},
    })
    if (!res.ok) {
      const text = await res.text().catch(() => res.statusText)
      throw new ApiError(res.status, extractErrorMessage(text, res.status))
    }
    const blob = await res.blob()
    return new Promise<string>((resolve, reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(reader.result as string)
      reader.onerror = () => reject(reader.error)
      reader.readAsDataURL(blob)
    })
  },
  // Fetches one byte range of a file via a Range header (e.g. bytes 0-65535
  // of a corpus file's content), for PDFViewerPanel's PDFDataRangeTransport -
  // lets pdf.js request small chunks as it needs them instead of pulling the
  // whole document across IPC as one base64 blob before it can render
  // anything. totalLength reflects the server's real Content-Range total
  // when Range was honored (206); if it fell back to a plain 200, this is
  // just that response's own Content-Length, and the caller only gets the
  // fetched slice, not a genuine partial-content optimization for that call.
  getFileRange: async (path: string, start: number, end: number): Promise<{ data: ArrayBuffer; totalLength: number; contentType: string }> => {
    const token = currentToken()
    const res = await fetch(`${apiBase()}${path}`, {
      headers: { Range: `bytes=${start}-${end}`, ...(token ? { Authorization: `Bearer ${token}` } : {}) },
    })
    if (!res.ok && res.status !== 206) {
      const text = await res.text().catch(() => res.statusText)
      throw new ApiError(res.status, extractErrorMessage(text, res.status))
    }
    const contentRange = res.headers.get('content-range')
    const totalMatch = contentRange ? /\/(\d+)$/.exec(contentRange) : null
    const totalLength = totalMatch ? Number(totalMatch[1]) : Number(res.headers.get('content-length') || 0)
    const data = await res.arrayBuffer()
    return { data, totalLength, contentType: res.headers.get('content-type') || 'application/octet-stream' }
  },
}
