import { useEffect, useState, type RefObject } from 'react'
import { useOverlayStore } from '@renderer/stores/overlay'

const DIALOG_SELECTOR = '[role="dialog"], [aria-modal="true"], [role="menu"], [role="listbox"]'

type Box = { left: number; top: number; right: number; bottom: number; width: number; height: number }

/**
 * Whether dialogs cover the view in `area`: a modal one wherever its box is, since its shade covers the window; any other
 * only where it is drawn over the view. While the view's place is not known, any dialog does.
 */
export function covers(dialogs: readonly { modal: boolean; rect: Box }[], area: Box | undefined): boolean {
  return dialogs.some(({ modal, rect }) => {
    if (modal || !area) return true
    if (rect.width <= 0 || rect.height <= 0) return false
    return rect.left < area.right && rect.right > area.left && rect.top < area.bottom && rect.bottom > area.top
  })
}

function dialogOver(area: Element | null): boolean {
  const dialogs = Array.from(document.querySelectorAll(DIALOG_SELECTOR), (element) => ({
    modal: element.getAttribute('aria-modal') === 'true',
    rect: element.getBoundingClientRect(),
  }))
  return covers(dialogs, area?.getBoundingClientRect())
}

/**
 * Whether a dialog is drawn over the browser panel's view, which is in `area`. The view is native and drawn above the whole
 * interface: a dialog, a menu, a search or the notifications under it would be hidden, so the panel takes its view off while
 * one covers it. A menu or a list counts only where it is drawn over the view. Every dialog of the app carries role="dialog" (and aria-modal when it shades the window), which is watched in
 * the page, and the modals that report themselves (overlay store) count too.
 */
export function useCoveredByDialog(area: RefObject<Element | null>): boolean {
  const modalOpen = useOverlayStore((state) => state.modalOpen)
  const [dialog, setDialog] = useState(false)

  useEffect(() => {
    let frame: number | null = null
    const check = () => {
      frame = null
      setDialog(dialogOver(area.current))
    }
    // The chat changes the page many times a second while it streams: one check per frame at most.
    const later = () => {
      if (frame === null) frame = window.requestAnimationFrame(check)
    }
    const observer = new MutationObserver(later)
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['role', 'aria-modal', 'style', 'class'] })
    // A place kept for the view is told on the page's root, and moves what stands beside it.
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['style'] })
    window.addEventListener('resize', later)
    check()
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', later)
      if (frame !== null) window.cancelAnimationFrame(frame)
    }
  }, [area])

  return modalOpen || dialog
}
