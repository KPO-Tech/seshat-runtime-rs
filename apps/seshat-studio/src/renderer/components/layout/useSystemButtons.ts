import { useEffect, type RefObject } from 'react'
import { native } from '@renderer/native'

const ON_WINDOWS = typeof navigator !== 'undefined' && /Windows/.test(navigator.userAgent)

/** Whether the system draws the window's buttons over the title bar (Windows, in the app): the page then draws none. */
export const SYSTEM_BUTTONS = ON_WINDOWS && Boolean(native?.window.setTitleBar)

/** The room the system's buttons take at the right of the title bar, in the page's pixels at any zoom. */
export const SYSTEM_BUTTONS_WIDTH = 'calc(100vw - env(titlebar-area-x, 0px) - env(titlebar-area-width, 100vw))'

/** `#rrggbbaa` of a colour given by its four channels. */
export function hexOfChannels(channels: Iterable<number>): string {
  return `#${Array.from(channels, (channel) => channel.toString(16).padStart(2, '0')).join('')}`
}

/** How dark a dialog's shade makes what is under it, about: the dialogs shade between 45 and 55 %. */
export const SHADE = 0.5

/** `#rrggbbaa` darkened as a black layer of the given strength would, the opacity kept. */
export function shaded(hex: string, strength = SHADE): string {
  const channels = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})?$/i.exec(hex)
  if (!channels) return hex
  const dark = [1, 2, 3].map((i) => Math.round(parseInt(channels[i], 16) * (1 - strength)))
  return hexOfChannels([...dark, channels[4] ? parseInt(channels[4], 16) : 255])
}

/**
 * Tells the shell what the system's buttons look like over this bar: its background, its text colour for their symbols and
 * its height above its line. Said again when the theme changes.
 */
export function useSystemButtons(bar: RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    if (!SYSTEM_BUTTONS) return undefined
    // Any CSS colour a theme computes is read back as the four channels it draws.
    const pen = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
    const hex = (colour: string) => {
      if (!pen) return ''
      pen.clearRect(0, 0, 1, 1)
      pen.fillStyle = colour
      pen.fillRect(0, 0, 1, 1)
      return hexOfChannels(pen.getImageData(0, 0, 1, 1).data)
    }
    let said = ''
    let frame = 0
    const say = () => {
      frame = 0
      const element = bar.current
      if (!element) return
      const style = getComputedStyle(element)
      // The system draws its buttons over the page, so a dialog's shade does not reach them: they are shaded here, or they glow over it.
      const dim = document.querySelector('[aria-modal="true"]') !== null
      const tint = (colour: string) => (dim ? shaded(hex(colour)) : hex(colour))
      const look = { color: tint(style.backgroundColor), symbolColor: tint(style.color), height: element.clientHeight }
      const next = JSON.stringify(look)
      if (next === said) return
      said = next
      void native?.window.setTitleBar?.(look).catch(() => {
        said = ''
      })
    }
    const later = () => {
      if (!frame) frame = requestAnimationFrame(say)
    }
    // A theme changes an attribute of the page's root, or the style sheet of a theme the person edits.
    const watcher = new MutationObserver(later)
    watcher.observe(document.documentElement, { attributes: true })
    watcher.observe(document.head, { childList: true, subtree: true, characterData: true })
    // A dialog opens or closes: a node of the page comes or goes.
    watcher.observe(document.body, { childList: true, subtree: true })
    later()
    return () => {
      watcher.disconnect()
      cancelAnimationFrame(frame)
    }
  }, [bar])
}
