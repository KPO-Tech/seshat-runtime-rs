import { native } from '@renderer/native'

/** Opens `url` in the person's own browser; false when that could not be done. */
export async function openInBrowser(url: string): Promise<boolean> {
  try {
    if (native) await native.openExternal(url)
    else window.open(url, '_blank', 'noopener,noreferrer')
    return true
  } catch {
    return false
  }
}
