import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { DownloadMenu } from './DownloadMenu'
import { useTranslation } from 'react-i18next'

const ExpandedContext = createContext(false)

/** True inside a figure that already has its buttons: a table inside a site sketch is part of the picture, and has none of its own. */
const FigureContext = createContext(false)

/** True inside the large view, where a component can take more room. */
export const useExpanded = () => useContext(ExpandedContext)

type Props = {
  label: string
  children: ReactNode
  /**
   * What the corner button does. "expand" opens the content in a large view, offered when it is too big for the column (or forced);
   * "download" is for a figure that is fine as it is: the button saves it as an image, and there is no large view.
   */
  mode?: 'expand' | 'download'
  /** Offer the button even when nothing overflows, for a component that is long rather than wide. */
  force?: boolean
  /** Offer the button when the content is taller than this many pixels. */
  maxHeight?: number
  /** Keep the inline content scrollable sideways (a table); a drawing wraps and does not need it. */
  scrollX?: boolean
  /** The frame around the content, in the answer and in the large view. */
  className?: string
}

const ABOVE_BUTTON =
  'flex h-6 w-6 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text focus-visible:bg-[var(--surface-hover)]'

function ExpandIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M9.5 2.5h4v4M6.5 13.5h-4v-4M13.5 2.5 9 7M2.5 13.5 7 9" />
    </svg>
  )
}

function CloseIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
      <path d="M3.5 3.5l9 9M12.5 3.5l-9 9" />
    </svg>
  )
}

function LargeView({ label, onClose, className, children }: { label: string; onClose: () => void; className?: string; children: ReactNode }) {
  const { t } = useTranslation('chat')
  const close = useRef<HTMLButtonElement>(null)
  const figure = useRef<HTMLDivElement>(null)

  useEffect(() => close.current?.focus(), [])

  // While the download menu is open, Esc belongs to it.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || document.querySelector('[role="menu"]')) return
      event.stopPropagation()
      onClose()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [onClose])

  return createPortal(
    <div className="fixed inset-0 z-[60] flex items-center justify-center bg-black/55 p-6" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div role="dialog" aria-modal="true" aria-label={label} className="flex max-h-full w-full max-w-[min(96vw,1700px)] flex-col overflow-hidden rounded-xl border border-app-border bg-[var(--surface-panel)] shadow-2xl">
        <div className="flex shrink-0 items-center justify-between gap-3 border-0 border-b border-solid border-app-border-subtle px-4 py-2.5">
          <div className="truncate text-[13px] font-semibold text-app-text">{label}</div>
          <div className="flex shrink-0 items-center gap-1">
            <DownloadMenu
              label={label}
              target={() => figure.current}
              buttonClassName="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-secondary hover:bg-[var(--surface-hover)] hover:text-app-text"
            />
            <button ref={close} type="button" onClick={onClose} aria-label={t('chat.richblocks.view.expand.expandable.close')} className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-secondary hover:bg-[var(--surface-hover)] hover:text-app-text">
              <CloseIcon />
            </button>
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-auto px-5 pb-5 pt-2">
          <ExpandedContext.Provider value>
            {/* A readable width, centred: a figure stretched over the whole window looks out of shape. Wider content still grows and scrolls. */}
            <div ref={figure} className={`mx-auto w-fit min-w-[min(100%,72rem)] ${className ?? ''}`}>
              {children}
            </div>
          </ExpandedContext.Provider>
        </div>
      </div>
    </div>,
    document.body
  )
}

/** Shows the content in the answer, with a corner button that opens it in a large view or saves it as an image. */
export function Expandable({ label, children, mode = 'expand', force = false, maxHeight, scrollX = false, className = '' }: Props) {
  const { t } = useTranslation('chat')
  const box = useRef<HTMLDivElement>(null)
  const [tooBig, setTooBig] = useState(false)
  const [open, setOpen] = useState(false)
  const nested = useContext(FigureContext)
  const inside = useExpanded() || nested

  useLayoutEffect(() => {
    const element = box.current
    if (!element || inside || mode === 'download') return
    const measure = () => {
      const wide = element.scrollWidth > element.clientWidth + 1
      const tall = maxHeight !== undefined && element.scrollHeight > maxHeight
      setTooBig(wide || tall)
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [inside, mode, maxHeight, children])

  if (inside) return <>{children}</>
  const offer = force || tooBig

  return (
    <div className={`group/expand relative ${className}`}>
      <FigureContext.Provider value>
        <div ref={box} className={scrollX ? 'overflow-x-auto' : undefined}>
          {children}
        </div>
      </FigureContext.Provider>
      {/* The buttons sit over the top right corner, outside the picture, and are seen only while the mouse is on the figure: save it as an image, and open it large when it is too big for the column. */}
      <div className="pointer-events-none absolute right-0 top-0 flex -translate-y-full items-center gap-0.5 opacity-0 transition-opacity duration-150 focus-within:pointer-events-auto focus-within:opacity-100 group-hover/expand:pointer-events-auto group-hover/expand:opacity-100">
        <DownloadMenu label={label} target={() => (box.current?.firstElementChild as HTMLElement | null) ?? box.current} buttonClassName={ABOVE_BUTTON} />
        {offer && mode === 'expand' && (
          <button type="button" onClick={() => setOpen(true)} title={t('chat.richblocks.view.expand.expandable.openInALargeView')} aria-label={t('chat.richblocks.view.expand.expandable.openLarge', { label })} className={ABOVE_BUTTON}>
            <ExpandIcon />
          </button>
        )}
      </div>
      {open && (
        <LargeView label={label} className={className} onClose={() => setOpen(false)}>
          {children}
        </LargeView>
      )}
    </div>
  )
}
