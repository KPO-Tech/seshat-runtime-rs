import { useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { tooltipPlacement, type TooltipPosition, type TooltipSide } from './tooltipPlacement'

type Props = {
  /** What the entry is, or the whole text a truncated one hides, shown once the pointer has rested on it. */
  label: string
  /** The trigger: one element (a button), which the tooltip takes without taking room itself. */
  children: ReactNode
  /** The rail's way is to the right; a row of text takes `bottom`. The bubble flips when the window has no room there. */
  side?: TooltipSide
  /** How long the pointer (or the keyboard's focus) rests before the bubble shows, in ms. */
  delay?: number
  /** Off when the label is already written beside the icon. */
  disabled?: boolean
  /** A long text (a command, a path): the bubble wraps instead of staying on one line. */
  multiline?: boolean
  /** Added to the bubble, for a font or a colour of its own. */
  className?: string
}

/**
 * The name of an icon of the rail, after the pointer has rested on it: a bubble beside the entry, drawn at the window's
 * edge so no panel can clip it. The wrapper takes no box (`contents`), so the entry keeps its own layout and is the one
 * measured; the portal goes to the window's body, apart from the rail.
 */
export function Tooltip({ label, children, side = 'right', delay = 1000, disabled = false, multiline = false, className }: Props) {
  const trigger = useRef<HTMLSpanElement>(null)
  const timer = useRef<number | null>(null)
  const [position, setPosition] = useState<TooltipPosition | null>(null)

  function clearTimer() {
    if (timer.current !== null) {
      window.clearTimeout(timer.current)
      timer.current = null
    }
  }

  function hide() {
    clearTimer()
    setPosition(null)
  }

  function show(wait: number) {
    if (disabled || !label) return
    clearTimer()
    timer.current = window.setTimeout(() => {
      timer.current = null
      // The wrapper has no box of its own: its one child is what the point rests on and what is measured.
      const element = (trigger.current?.firstElementChild ?? trigger.current) as HTMLElement | null
      if (!element) return
      setPosition(tooltipPlacement(element.getBoundingClientRect(), side, { width: window.innerWidth, height: window.innerHeight }))
    }, wait)
  }

  useEffect(() => clearTimer, [])

  useEffect(() => {
    if (!position) return
    window.addEventListener('scroll', hide, true)
    window.addEventListener('resize', hide)
    return () => {
      window.removeEventListener('scroll', hide, true)
      window.removeEventListener('resize', hide)
    }
  }, [position])

  return (
    <>
      <span
        ref={trigger}
        className="contents"
        onPointerEnter={() => show(delay)}
        onPointerLeave={hide}
        onPointerDown={hide}
        onBlur={hide}
        onFocus={(event) => {
          // A click focuses a button too; only a focus reached with the keyboard shows the name at once.
          const element = event.currentTarget.firstElementChild
          if (element instanceof HTMLElement && element.matches(':focus-visible')) show(0)
        }}
        onKeyDown={(event) => {
          if (event.key === 'Escape') hide()
        }}
      >
        {children}
      </span>
      {position &&
        createPortal(
          <span
            role="tooltip"
            style={position}
            className={[
              'pointer-events-none fixed z-[70] select-none rounded-md border border-[var(--border-soft)] bg-[var(--surface-menu)] px-2 py-1 text-[11.5px] font-medium text-[var(--text-primary)] shadow-[0_8px_20px_rgba(0,0,0,0.25)]',
              multiline ? 'max-w-[min(480px,calc(100vw-24px))] whitespace-normal break-words leading-relaxed' : 'max-w-[240px] whitespace-nowrap',
              className ?? '',
            ].join(' ')}
          >
            {label}
          </span>,
          document.body
        )}
    </>
  )
}
