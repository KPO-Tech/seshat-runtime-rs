// Where the host listens and the token its routes need. The desktop shell starts the host inside its own process on a
// free loopback port and tells the page both before the first render (`initBackend`); in a plain browser, for
// development, they come from `VITE_BACKEND` and `VITE_BACKEND_TOKEN`.
import { native } from '@renderer/native'

type BackendConfig = { origin: string; token: string | null }

let config: BackendConfig = {
  origin: import.meta.env.VITE_BACKEND ?? 'http://127.0.0.1:8090',
  token: import.meta.env.VITE_BACKEND_TOKEN ?? null
}

/** Asks the shell where the host is. Without a shell, the development values stay. */
export async function initBackend(): Promise<void> {
  if (!native) return
  const { origin, token } = await native.backend()
  config = { origin, token }
}

/** The root of the API: `<origin>/api/v1`. */
export function apiBase(): string {
  return `${config.origin}/api/v1`
}

/** The address of the host without the API path. */
export function backendOrigin(): string {
  return config.origin
}

/** The token the host gave the shell (the session's own token, once there is one, replaces it in `api/client.ts`). */
export function backendToken(): string | null {
  return config.token
}
