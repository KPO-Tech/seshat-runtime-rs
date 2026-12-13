import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { matching, stepped, type Choice } from './choices'

type Props = {
  /** What is chosen here, for screen readers. */
  label: string
  value: string
  /** Shown on the button when no choice is `value`. */
  fallback?: string
  choices: Choice[]
  onChoose: (id: string) => void
  /** Hint of the search field. */
  search: string
  /** Said when nothing matches. */
  none: string
  /** Said under the list, when it does not hold everything. */
  note?: string
  icon?: ReactNode
}

/**
 * A list to choose one thing from, drawn by the app: a button, and under it a search with the choices, the one in use
 * ticked. Arrows move, Enter chooses, Escape and a click elsewhere close.
 */
export function SearchSelect({ label, value, fallback, choices, onChoose, search, none, note, icon }: Props) {
  const [open, setOpen] = useState(false)
  const [typed, setTyped] = useState('')
  const [active, setActive] = useState(0)
  const root = useRef<HTMLDivElement>(null)
  const list = useRef<HTMLUListElement>(null)
  const id = useId()
  const shown = open ? matching(choices, typed) : []
  const current = choices.find((choice) => choice.id === value)

  useEffect(() => {
    if (!open) return
    const outside = (event: MouseEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', outside)
    return () => document.removeEventListener('mousedown', outside)
  }, [open])

  // The highlighted choice is kept in sight.
  useEffect(() => {
    if (open) list.current?.children[active]?.scrollIntoView({ block: 'nearest' })
  }, [open, active])

  const show = () => {
    setTyped('')
    setActive(Math.max(0, choices.findIndex((choice) => choice.id === value)))
    setOpen(true)
  }
  const choose = (choice: Choice) => {
    setOpen(false)
    if (choice.id !== value) onChoose(choice.id)
  }
  const keys = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.stopPropagation()
      setOpen(false)
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      setActive((from) => stepped(from, event.key === 'ArrowDown' ? 1 : -1, shown.length))
    } else if (event.key === 'Enter') {
      event.preventDefault()
      const choice = shown[active]
      if (choice) choose(choice)
    }
  }

  return (
    <div ref={root} className="relative min-w-0">
      <button
        type="button"
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        className={`flex h-7 max-w-[240px] cursor-pointer items-center gap-1.5 rounded-[7px] border bg-[var(--surface-muted)] px-2 text-[12px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)] ${open ? 'border-[var(--accent-primary)]' : 'border-[var(--border-soft)]'}`}
        onClick={() => (open ? setOpen(false) : show())}
      >
        {icon && <span className="flex shrink-0 text-[var(--text-muted)]">{icon}</span>}
        <span className="min-w-0 truncate">{current?.label ?? fallback ?? value}</span>
        <span aria-hidden="true" className="shrink-0 text-[9px] text-[var(--text-muted)]">▼</span>
      </button>
      {open && (
        <div className="absolute left-0 top-full z-40 mt-1.5 flex w-[300px] max-w-[80vw] flex-col overflow-hidden rounded-xl border border-app-border-subtle bg-[var(--surface-panel)] shadow-[var(--shadow-medium)]">
          <div className="border-b border-[var(--border-soft)] p-1.5">
            <input
              autoFocus
              type="text"
              role="combobox"
              aria-expanded="true"
              aria-controls={id}
              aria-activedescendant={shown[active] ? `${id}-${active}` : undefined}
              aria-label={search}
              placeholder={search}
              value={typed}
              className="h-7 w-full rounded-[7px] border border-[var(--border-soft)] bg-[var(--surface-muted)] px-2 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
              onChange={(event) => { setTyped(event.target.value); setActive(0) }}
              onKeyDown={keys}
            />
          </div>
          <ul ref={list} id={id} role="listbox" aria-label={label} className="m-0 max-h-[320px] list-none overflow-y-auto p-1">
            {shown.map((choice, index) => (
              <li
                key={choice.id}
                id={`${id}-${index}`}
                role="option"
                aria-selected={choice.id === value}
                className={`flex cursor-pointer items-center gap-2 rounded-lg px-2.5 py-1.5 text-[12.5px] text-[var(--text-primary)] ${index === active ? 'bg-[var(--surface-hover)]' : ''}`}
                onMouseEnter={() => setActive(index)}
                onClick={() => choose(choice)}
              >
                <span aria-hidden="true" className="w-3 shrink-0 text-[var(--accent-text)]">{choice.id === value ? '✓' : ''}</span>
                <span className="min-w-0 flex-1 truncate" title={choice.label}>{choice.label}</span>
                {choice.tags?.map((tag) => (
                  <span key={tag} className="shrink-0 rounded-full border border-[var(--border-soft)] px-1.5 text-[10.5px] text-[var(--text-muted)]">{tag}</span>
                ))}
              </li>
            ))}
          </ul>
          {shown.length === 0 && <p className="m-0 px-3 pb-2.5 text-[12px] text-[var(--text-muted)]">{none}</p>}
          {note && <p className="m-0 border-t border-[var(--border-soft)] px-3 py-1.5 text-[11px] text-[var(--text-muted)]">{note}</p>}
        </div>
      )}
    </div>
  )
}
