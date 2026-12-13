import { api } from '@renderer/api/client'

/** A browser found on the machine; `supported` is false for one that cannot be driven yet (Firefox). */
export type InstalledBrowser = {
  id: string
  name: string
  path: string
  supported: boolean
}

/** What a conversation's pages load when it starts. */
export type NetworkPreset = 'default' | 'text_only' | 'aggressive'

/** An engine a lone word in the browser panel's address bar is looked up with: where its query goes. */
export type SearchEngine = { id: string; name: string; url: string }

/** The browser the agent is given: `auto` is Playwright's once it runs, Seshat's own otherwise. */
export type AgentBrowser = 'auto' | 'seshat' | 'playwright'

/** The browser settings of the host (`GET /settings/browser`). */
export type BrowserSettings = {
  /** `internal`, or the id of an installed browser. */
  choice: string
  /** The id of the internal browser (`internal`). */
  internal: string
  /** Whether a Chromium-family browser was found for the internal one. */
  internal_available: boolean
  installed: InstalledBrowser[]
  network: NetworkPreset
  network_presets: NetworkPreset[]
  /** The engine a lone word is looked up with, and the ones offered. */
  search: string
  search_engines: SearchEngine[]
  /** Which browser the agent is given, one at a time: `auto`, `seshat` or `playwright`, the values offered, and the one it has now. */
  agent: AgentBrowser
  agent_choices: AgentBrowser[]
  agent_now: 'seshat' | 'playwright'
  /** The folder in use, and whether it was chosen (else `<data>/downloads`). */
  downloads: { folder: string; custom: boolean }
}

/** A change: any of them; `downloads: null` goes back to the default folder. */
export type BrowserChange = { choice?: string; network?: NetworkPreset; search?: string; agent?: AgentBrowser; downloads?: string | null }

export const fetchBrowserSettings = () => api.get<BrowserSettings>('/settings/browser')
export const saveBrowserSettings = (change: BrowserChange) => api.put<BrowserSettings>('/settings/browser', change)
