import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { createPortal } from 'react-dom'
import { Check, Right } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import type { ProviderModel } from '@renderer/api/types'
import { ProviderIcon } from '@renderer/components/ui/ProviderIcon'
import { stepped } from '@renderer/components/ui/choices'
import { fetchProviderModels, useProviders } from '@renderer/hooks/useProviders'
import { contextSize, modelRows, providerInUse } from '@renderer/lib/roleModels'
import { useProvidersStore } from '@renderer/stores/providers'

const WIDTH = 320
const HEIGHT = 440
const MARGIN = 12

type Row = { value: string | null; name: string; note?: string; tag?: string }
type Spot = { top: number; right: number; height: number }

/**
 * The role's model: a button, and a list of fixed size that opens beside the side column, to its left. Only the models
 * of the provider in use are offered; another name can still be typed and taken.
 */
export function ModelField({ value, onChange }: { value: string | null | undefined; onChange: (model: string | null) => void }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.teams.model.${name}`
  useProviders()
  const provider = providerInUse(useProvidersStore((state) => state.providers))
  const providerId = provider?.id
  const [models, setModels] = useState<ProviderModel[] | null>(null)
  const [spot, setSpot] = useState<Spot | null>(null)
  const [typed, setTyped] = useState('')
  const [active, setActive] = useState(0)
  const trigger = useRef<HTMLButtonElement>(null)
  const flyout = useRef<HTMLDivElement>(null)
  const list = useRef<HTMLUListElement>(null)
  const open = spot !== null

  useEffect(() => {
    if (!providerId) return
    let stale = false
    fetchProviderModels(providerId)
      .then((found) => !stale && setModels(found))
      .catch(() => !stale && setModels([]))
    return () => {
      stale = true
    }
  }, [providerId])

  useEffect(() => {
    if (!open) return
    const outside = (event: MouseEvent) => {
      const target = event.target as Node
      if (!flyout.current?.contains(target) && !trigger.current?.contains(target)) setSpot(null)
    }
    const moved = () => setSpot(null)
    document.addEventListener('mousedown', outside)
    window.addEventListener('resize', moved)
    return () => {
      document.removeEventListener('mousedown', outside)
      window.removeEventListener('resize', moved)
    }
  }, [open])

  useEffect(() => {
    if (open) list.current?.children[active]?.scrollIntoView({ block: 'nearest' })
  }, [open, active])

  const fallback = provider?.model_id ?? ''
  const words = typed.trim()
  const found = modelRows(models ?? [], value, words)
  const rows: Row[] = [
    ...(words ? [] : [{ value: null, name: t(key('default')), note: fallback }]),
    ...found.map((row) => ({ value: row.id, name: row.name, note: row.name === row.id ? '' : row.id, tag: row.unlisted ? t(key('unlisted')) : contextSize(row.context) })),
    // A name the list does not hold can still be given to the role.
    ...(words && !found.some((row) => row.id === words) ? [{ value: words, name: t(key('use'), { name: words }) }] : []),
  ]

  const show = () => {
    const button = trigger.current?.getBoundingClientRect()
    if (!button) return
    const column = trigger.current?.closest('aside')?.getBoundingClientRect() ?? button
    const height = Math.min(HEIGHT, window.innerHeight - 2 * MARGIN)
    setTyped('')
    setActive(Math.max(0, value ? modelRows(models ?? [], value, '').findIndex((row) => row.id === value) + 1 : 0))
    setSpot({
      top: Math.max(MARGIN, Math.min(button.top - 80, window.innerHeight - height - MARGIN)),
      right: window.innerWidth - column.left + 8,
      height,
    })
  }
  const close = () => {
    setSpot(null)
    trigger.current?.focus()
  }
  const choose = (row: Row) => {
    onChange(row.value)
    close()
  }
  const keys = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      // Not the side column's Escape: only the list closes.
      event.preventDefault()
      close()
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      setActive((from) => stepped(from, event.key === 'ArrowDown' ? 1 : -1, rows.length))
    } else if (event.key === 'Enter') {
      event.preventDefault()
      const row = rows[active]
      if (row) choose(row)
    }
  }

  const current = value ? modelRows(models ?? [], value, '').find((row) => row.id === value)?.name : undefined

  return (
    <>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => (open ? close() : show())}
        className={`flex min-h-10 w-full cursor-pointer items-center gap-2.5 rounded-lg border bg-[var(--surface-muted)] px-2.5 py-1.5 text-left hover:border-[var(--border-strong)] ${open ? 'border-[var(--accent-primary)]' : 'border-[var(--border-soft)]'}`}
      >
        {provider && <ProviderIcon provider={provider.provider} size={20} className="shrink-0" />}
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[13px] font-semibold text-[var(--text-primary)]">{current ?? value ?? t(key('default'))}</span>
          {!value && fallback && <span className="block truncate text-[11px] text-[var(--text-muted)]">{fallback}</span>}
        </span>
        <Right size={14} className={`shrink-0 text-[var(--text-muted)] ${open ? 'rotate-180' : ''}`} />
      </button>
      {spot &&
        createPortal(
          <div
            ref={flyout}
            onKeyDown={keys}
            style={{ top: spot.top, right: spot.right, width: WIDTH, height: spot.height }}
            className="fixed z-50 flex flex-col overflow-hidden rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] shadow-[var(--shadow-medium)]"
          >
            <div className="flex shrink-0 flex-col gap-2 border-b border-[var(--border-soft)] p-2.5">
              <div className="flex items-center gap-2">
                {provider && <ProviderIcon provider={provider.provider} size={18} className="shrink-0" />}
                <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-[var(--text-primary)]">
                  {provider ? t(key('of'), { name: provider.name }) : t(key('noProvider'))}
                </span>
              </div>
              <input
                autoFocus
                value={typed}
                placeholder={t(key('search'))}
                aria-label={t(key('search'))}
                onChange={(event) => {
                  setTyped(event.target.value)
                  setActive(0)
                }}
                className="h-8 w-full rounded-lg border border-[var(--border-soft)] bg-[var(--surface-muted)] px-2.5 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
              />
            </div>
            <ul ref={list} role="listbox" aria-label={t(key('search'))} className="m-0 min-h-0 flex-1 list-none overflow-y-auto p-1.5">
              {rows.map((row, index) => {
                const chosen = (value ?? null) === row.value
                return (
                  <li
                    key={row.value ?? ''}
                    role="option"
                    aria-selected={chosen}
                    onMouseEnter={() => setActive(index)}
                    onClick={() => choose(row)}
                    className={`flex cursor-pointer items-center gap-2 rounded-lg px-2.5 py-1.5 ${index === active ? 'bg-[var(--surface-hover)]' : ''}`}
                  >
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[12.5px] font-medium text-[var(--text-primary)]">{row.name}</span>
                      {row.note && <span className="block truncate text-[11px] text-[var(--text-muted)]">{row.note}</span>}
                    </span>
                    {row.tag && <span className="shrink-0 text-[10.5px] text-[var(--text-muted)]">{row.tag}</span>}
                    <span className="flex w-3.5 shrink-0 text-[var(--accent-text)]">{chosen && <Check size={14} />}</span>
                  </li>
                )
              })}
              {models === null && provider && <li className="px-2.5 py-1.5 text-[12px] text-[var(--text-muted)]">{t(key('loading'))}</li>}
            </ul>
          </div>,
          document.body,
        )}
    </>
  )
}
