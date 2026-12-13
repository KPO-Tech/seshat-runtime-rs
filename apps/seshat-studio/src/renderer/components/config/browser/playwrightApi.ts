import { api } from '@renderer/api/client'

/** The Node.js the engine runs on: the person's own, or the one Studio downloaded (`managed`). */
export type PlaywrightNode = { path: string; version: string; managed: boolean }

/** How the install of the engine is going: `state` is null before any install. */
export type PlaywrightInstall = {
  state: 'running' | 'done' | 'failed' | 'cancelled' | null
  /** `node`, `package`, `browser`, `starting` or `done`. */
  step: string
  downloaded: number
  total: number
  error: string | null
}

/** What the Playwright engine is (`GET /browser/playwright`). */
export type PlaywrightStatus = {
  node: PlaywrightNode | null
  package: string | null
  browser: string | null
  ready: boolean
  /** The folder of the browser's own profile: what is signed in there stays, and the agent uses it. */
  profile: string
  settings: { enabled: boolean; headed: boolean }
  install: PlaywrightInstall
  /** Whether the app should offer to install it (not installed, and not answered yet). */
  offer: boolean
}

export const fetchPlaywright = () => api.get<PlaywrightStatus>('/browser/playwright')
export const installPlaywright = () => api.post<PlaywrightStatus>('/browser/playwright/install', {})
export const cancelPlaywright = () => api.post<{ cancelled: boolean }>('/browser/playwright/cancel', {})
export const answerPlaywrightOffer = () => api.post<PlaywrightStatus>('/browser/playwright/offer-answered', {})
export const removePlaywright = () => api.delete<PlaywrightStatus>('/browser/playwright')
export const savePlaywright = (change: { enabled?: boolean; headed?: boolean }) => api.put<PlaywrightStatus>('/browser/playwright/settings', change)

/** The share of the file being downloaded, or 0 when no size is known. */
export function downloadPercent(install: PlaywrightInstall): number {
  return install.total > 0 ? (install.downloaded / install.total) * 100 : 0
}
