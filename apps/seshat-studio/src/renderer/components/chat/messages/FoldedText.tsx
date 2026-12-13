import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

/** The lines of a message shown before the rest is folded behind "More…". */
export const FOLD_AFTER_LINES = 25

/**
 * A long text of the person, folded after FOLD_AFTER_LINES lines (the height of that many lines of the chat's own text): a "More…" on a line of its
 * own unfolds it, "Less" folds it again. A short text is drawn as it is, with nothing added.
 */
export function FoldedText({ children, lines = FOLD_AFTER_LINES }: { children: ReactNode; lines?: number }) {
  const { t } = useTranslation('chat')
  const box = useRef<HTMLDivElement>(null)
  const [open, setOpen] = useState(false)
  const [folds, setFolds] = useState(false)

  // Whether the text is taller than the fold: measured while folded, and again when the text or the width changes.
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    const measure = () => {
      if (!open) setFolds(el.scrollHeight > el.clientHeight + 2)
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [open, children])

  return (
    <>
      <div
        ref={box}
        className={open ? undefined : 'overflow-hidden'}
        style={open ? undefined : { maxHeight: `calc(var(--chat-font-size) * 1.72 * ${lines})` }}
      >
        {children}
      </div>
      {folds && (
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((now) => !now)}
          className="mt-1 block cursor-pointer border-0 bg-transparent p-0 text-left text-[12px] font-medium text-app-text-muted hover:text-app-text"
        >
          {open ? t('chat.messages.messageItem.less') : t('chat.messages.messageItem.more')}
        </button>
      )}
    </>
  )
}
