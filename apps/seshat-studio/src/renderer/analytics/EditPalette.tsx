// What edit mode offers to put on the grid (phase 33, 33.10c, after Superset's "Charts" and "Layout elements"): the results already
// computed in the project, and the elements. Dragged onto the grid, or added at the bottom by the button.
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChartHistogram, Check, DividingLine, FontSize, ListTwo, Calculator, Plus, TextMessage } from '@icon-park/react'
import { listResults, type OfferedResult } from './dashboardApi'
import { SIZES, type NewTile, type Tile } from './dashboardLayout'

const ELEMENT_LABEL = { heading: 'elementHeading', text: 'elementText', divider: 'elementDivider' } as const

export type Order = 'recent' | 'name' | 'type'

export function shownResults(results: OfferedResult[], search: string, order: Order): OfferedResult[] {
  const plain = (text: string) => text.normalize('NFD').replace(/\p{Diacritic}/gu, '').toLowerCase()
  const wanted = plain(search.trim())
  const number = (result: OfferedResult) => Number(result.result.slice(2))
  return results
    .filter((result) => !wanted || plain(`${result.title} ${result.columns.join(' ')}`).includes(wanted))
    .sort((a, b) => {
      if (order === 'name') return a.title.localeCompare(b.title)
      return order === 'type' ? a.kind.localeCompare(b.kind) || number(b) - number(a) : number(b) - number(a)
    })
}

const ICONS = { figure: Calculator, chart: ChartHistogram, table: ListTwo, heading: FontSize, text: TextMessage, divider: DividingLine }

export function EditPalette({ project, tab, tiles, onAdd, onDragged }: { project: string; tab: 'results' | 'elements'; tiles: Tile[]; onAdd: (tile: NewTile) => void; onDragged: (tile: NewTile | null) => void }) {
  const { t } = useTranslation('chat')
  const [results, setResults] = useState<OfferedResult[] | null>(null)
  const [search, setSearch] = useState('')
  const [order, setOrder] = useState<Order>('recent')

  useEffect(() => {
    let live = true
    listResults(project)
      .then((found) => live && setResults(found.results))
      .catch(() => live && setResults([]))
    return () => {
      live = false
    }
  }, [project])

  const used = new Set(tiles.map((tile) => tile.result))
  const entry = (key: string, tile: NewTile, label: string, detail?: string, placed?: boolean) => {
    const Icon = ICONS[tile.kind]
    return (
      <li
        key={key}
        draggable
        onDragStart={(event) => {
          // Some text has to travel with the drag for it to start everywhere.
          event.dataTransfer.setData('text/plain', label)
          onDragged(tile)
        }}
        onDragEnd={() => onDragged(null)}
        className="flex cursor-grab items-center gap-2 rounded-[8px] border border-app-border-subtle bg-app-surface px-2 py-1.5 hover:border-[var(--accent-primary)]"
      >
        <Icon size={14} className="shrink-0 text-app-text-muted" />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[12px] text-app-text" title={label}>
            {label}
          </span>
          {detail && <span className="block truncate text-[11px] text-app-text-muted">{detail}</span>}
        </span>
        {placed && <Check size={12} className="shrink-0 text-[var(--accent-primary)]" aria-label={t('chat.analytics.paletteUsed')} />}
        <button
          type="button"
          aria-label={t('chat.analytics.paletteAdd', { name: label })}
          title={t('chat.analytics.paletteAdd', { name: label })}
          onClick={() => onAdd(tile)}
          className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text"
        >
          <Plus size={13} />
        </button>
      </li>
    )
  }

  const element = (kind: 'heading' | 'text' | 'divider') => {
    const title = kind === 'divider' ? '' : t(`chat.analytics.${ELEMENT_LABEL[kind]}`)
    return entry(kind, { kind, title, ...SIZES[kind], ...(kind === 'text' ? { text: '' } : {}) }, t(`chat.analytics.${ELEMENT_LABEL[kind]}`))
  }

  const field = 'h-7 rounded-[6px] border border-app-border-subtle bg-app-surface px-2 text-[12px] text-app-text'
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2 p-2">
      {tab === 'results' && (
        <>
          <input type="search" value={search} onChange={(event) => setSearch(event.target.value)} placeholder={t('chat.analytics.paletteSearch')} aria-label={t('chat.analytics.paletteSearch')} className={`${field} shrink-0`} />
          <select value={order} onChange={(event) => setOrder(event.target.value as Order)} aria-label={t('chat.analytics.paletteSort')} className={`${field} shrink-0 cursor-pointer`}>
            <option value="recent">{t('chat.analytics.paletteRecent')}</option>
            <option value="name">{t('chat.analytics.paletteName')}</option>
            <option value="type">{t('chat.analytics.paletteType')}</option>
          </select>
        </>
      )}
      <ul className="m-0 flex min-h-0 flex-1 list-none flex-col gap-1.5 overflow-y-auto p-0">
        {tab === 'elements'
          ? [element('heading'), element('text'), element('divider')]
          : shownResults(results ?? [], search, order).map((result) =>
              entry(result.result, { kind: result.kind, result: result.result, title: result.title, ...SIZES[result.kind] }, result.title, t('chat.analytics.paletteRows', { count: result.rows }), used.has(result.result))
            )}
        {tab === 'results' && results?.length === 0 && <li className="text-[12px] text-app-text-muted">{t('chat.analytics.paletteNone')}</li>}
      </ul>
    </div>
  )
}
