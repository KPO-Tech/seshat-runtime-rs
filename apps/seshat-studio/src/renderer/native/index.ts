// The desktop shell as the page sees it: Electron when the page runs in Seshat Studio's Electron window (the preload script puts a
// bridge on `window`), nothing in a plain browser (the web build for development), where the page falls back to what the web has.
import { electronNative } from './electron'
import type { Native } from './types'

export type { Backend, Native } from './types'

export const native: Native | undefined = typeof window !== 'undefined' && window.seshatElectron ? electronNative(window.seshatElectron) : undefined

/** Opens an address in the person's own browser: through the shell, or a new tab in a plain browser. */
export function openExternal(url: string): void {
  if (native) void native.openExternal(url)
  else window.open(url, '_blank', 'noopener')
}
