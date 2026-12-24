// The page of a dashboard being edited (phase 33, 33.10b, c, 33.11 and 33.14): a tile is taken anywhere and put anywhere, over
// another one too, resized from any edge, chosen by a click and then moved by the arrows, duplicated or removed; its words are
// written by a double click.
import { useEffect, useRef, useState, type RefObject } from 'react'
import { useTranslation } from 'react-i18next'
import { BringToFront, Close, Copy, Edit, SentToBack } from '@icon-park/react'
import './analytics.css'
import { AREA, duplicateTile, inPage, nudge, restack, TILE_CHROME, toPx, toUnits, type Box, type NewTile, type Tile } from './dashboardLayout'
import { pull, snap, type Guides } from './freeSnap'
import { ElementBody, hasBorder, tileFrame, wordStyle } from './TileCard'
import { TileBody } from './TileBody'

/** A title written in place: one step of the draft when it is left, not one per letter. */
export function TitleInput({ value, label, onChange, className, autoFocus }: { value: string; label: string; onChange: (value: string) => void; className: string; autoFocus?: boolean }) {
  const [text, setText] = useState(value)
  const [from, setFrom] = useState(value)
  // Undo and redo change the value under the field.
  if (from !== value) {
    setFrom(value)
    setText(value)
  }
  return (
    <input
      value={text}
      autoFocus={autoFocus}
      aria-label={label}
      placeholder={label}
      maxLength={120}
      onChange={(event) => setText(event.target.value)}
      onBlur={() => onChange(text)}
      onKeyDown={(event) => event.key === 'Enter' && event.currentTarget.blur()}
      className={`min-w-0 rounded-[3px] border border-app-border-subtle bg-transparent px-1 text-app-text outline-none focus:border-[var(--accent-primary)] ${className}`}
    />
  )
}

/** The eight places a chosen tile is pulled by. */
const HANDLES: [string, string][] = [
  ['nw', '-left-1 -top-1 cursor-nwse-resize'],
  ['n', 'left-1/2 -top-1 -ml-1 cursor-ns-resize'],
  ['ne', '-right-1 -top-1 cursor-nesw-resize'],
  ['e', '-right-1 top-1/2 -mt-1 cursor-ew-resize'],
  ['se', '-bottom-1 -right-1 cursor-nwse-resize'],
  ['s', '-bottom-1 left-1/2 -ml-1 cursor-ns-resize'],
  ['sw', '-bottom-1 -left-1 cursor-nesw-resize'],
  ['w', '-left-1 top-1/2 -mt-1 cursor-ew-resize']
]

const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }

type Props = {
  project: string
  tiles: Tile[]
  version: number
  /** How much the page is magnified: the pointer's moves are brought back to the page's own pixels. */
  scale: number
  selected: string
  onSelect: (id: string) => void
  onChange: (tiles: Tile[]) => void
  /** What the palette is dragging, to draw its place and make it where it is dropped. */
  dragged: RefObject<NewTile | null>
  onDrop: (tile: NewTile, x: number, y: number) => void
}

export function DashboardEditGrid({ project, tiles, version, scale, selected, onSelect: setSelected, onChange, dragged, onDrop }: Props) {
  const { t } = useTranslation('chat')
  const page = useRef<HTMLDivElement>(null)
  // The tile under the pointer, where it is for now: the draft takes one step when it is let go.
  const [live, setLive] = useState<{ id: string; box: Box; guides: Guides } | null>(null)
  const [writing, setWriting] = useState('')
  const set = (id: string, change: Partial<Tile>) => onChange(tiles.map((tile) => (tile.id === id ? { ...tile, ...change } : tile)))
  const remove = (id: string) => onChange(tiles.filter((tile) => tile.id !== id))
  const duplicate = (id: string) => {
    const copy = `new-${crypto.randomUUID()}`
    onChange(duplicateTile(tiles, id, copy))
    setSelected(copy)
  }

  // The keys of the chosen tile: the latest handlers, listened to once.
  const keys = useRef<(event: KeyboardEvent) => void>(() => undefined)
  keys.current = (event) => {
    if (!tiles.some((tile) => tile.id === selected) || (event.target as HTMLElement).closest?.('input,textarea,select,[contenteditable],[role="dialog"]')) return
    const arrow = ARROWS[event.key]
    const command = event.ctrlKey || event.metaKey
    if (arrow && !command) {
      const [dx, dy] = arrow
      const step = event.altKey ? 1 : 8
      onChange(nudge(tiles, selected, event.shiftKey ? { dw: dx * step, dh: dy * step } : { dx: dx * step, dy: dy * step }))
    } else if (event.key === 'Delete' || event.key === 'Backspace') remove(selected)
    else if (command && event.key.toLowerCase() === 'd') duplicate(selected)
    else if (event.key === 'Escape') setSelected('')
    else return
    event.preventDefault()
  }
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => keys.current(event)
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  // A taller board of before keeps its height; else a page's.
  const height = Math.max(AREA.h, ...tiles.map((tile) => toPx(tile).y + toPx(tile).h))
  /** Takes a tile by `edges` ('move' for all of it) and follows the pointer until it is let go. Alt leaves the guides. */
  const take = (event: React.PointerEvent, tile: Tile, edges: string) => {
    if (event.button !== 0 || (event.target as HTMLElement).closest('input,button,textarea')) return
    event.stopPropagation()
    setSelected(tile.id)
    const from = toPx(tile)
    const others = tiles.filter((other) => other.id !== tile.id).map(toPx)
    const start = { x: event.clientX, y: event.clientY }
    let last: Box | null = null
    const move = (next: PointerEvent) => {
      const dx = (next.clientX - start.x) / scale
      const dy = (next.clientY - start.y) / scale
      // A click that trembles is not a move.
      if (!last && Math.hypot(dx, dy) < 3) return
      const pulled = pull(from, edges, dx, dy)
      const snapped = next.altKey ? { box: pulled, guides: {} } : snap(pulled, others, edges)
      last = inPage(snapped.box, height)
      setLive({ id: tile.id, box: last, guides: snapped.guides })
    }
    const done = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', done)
      window.removeEventListener('pointercancel', done)
      setLive(null)
      if (last) set(tile.id, toUnits(last))
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', done)
    window.addEventListener('pointercancel', done)
  }
  /** Where the pointer is on the page, for what the dock drops. */
  const at = (event: React.DragEvent, made: NewTile) => {
    const frame = page.current!.getBoundingClientRect()
    const size = toPx({ x: 0, y: 0, w: made.w, h: made.h })
    return toUnits(inPage({ ...size, x: (event.clientX - frame.left) / scale, y: (event.clientY - frame.top) / scale }, height))
  }

  const button = (label: string, onClick: () => void, icon: React.ReactNode, pressed?: boolean) => (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={pressed}
      onClick={onClick}
      className="flex size-6 shrink-0 cursor-pointer items-center justify-center border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text"
    >
      {icon}
    </button>
  )
  const tools = (tile: Tile) => (
    <div className={`tile-tools absolute right-1 top-1 z-[3] flex overflow-hidden rounded-[4px] border border-app-border-subtle bg-app-surface ${selected === tile.id ? '' : 'opacity-0 group-hover:opacity-100 focus-within:opacity-100'}`}>
      {tiles.length > 1 && button(t('chat.analytics.formatFront'), () => onChange(restack(tiles, tile.id, 'front')), <BringToFront size={12} />)}
      {tiles.length > 1 && button(t('chat.analytics.formatBack'), () => onChange(restack(tiles, tile.id, 'back')), <SentToBack size={12} />)}
      {tile.kind !== 'divider' && button(t(tile.kind === 'text' ? 'chat.analytics.dashboardWrite' : 'chat.analytics.dashboardRename'), () => setWriting(tile.id), <Edit size={12} />)}
      {button(t('chat.analytics.dashboardDuplicate'), () => duplicate(tile.id), <Copy size={12} />)}
      {button(t('chat.analytics.dashboardRemove'), () => remove(tile.id), <Close size={12} />)}
    </div>
  )

  const title = (tile: Tile, className: string) =>
    writing === tile.id ? (
      <TitleInput
        autoFocus
        value={tile.title}
        label={t('chat.analytics.dashboardTileTitle')}
        onChange={(next) => {
          setWriting('')
          set(tile.id, { title: next.trim() || tile.title })
        }}
        className={`w-full ${className}`}
      />
    ) : (
      <span className={`block min-w-0 truncate ${className}`} onDoubleClick={() => setWriting(tile.id)}>
        {tile.title}
      </span>
    )

  const inside = (tile: Tile, px: Box) => {
    if (tile.kind === 'heading')
      return (
        <div className="flex h-full items-center px-2" style={wordStyle(tile)}>
          <div className="min-w-0 flex-1">{title(tile, '')}</div>
        </div>
      )
    if (tile.kind === 'divider') return <ElementBody tile={tile} />
    if (tile.kind === 'text') {
      if (writing === tile.id)
        return (
          <textarea
            autoFocus
            aria-label={t('chat.analytics.elementText')}
            placeholder={t('chat.analytics.elementTextStart')}
            defaultValue={tile.text ?? ''}
            maxLength={4000}
            onBlur={(event) => {
              setWriting('')
              set(tile.id, { text: event.target.value })
            }}
            className="h-full w-full resize-none border-0 bg-transparent px-3 py-1 font-mono text-[12px] text-app-text outline-none"
          />
        )
      return (
        <div className="h-full overflow-hidden" style={wordStyle(tile)} onDoubleClick={() => setWriting(tile.id)}>
          {tile.text ? <ElementBody tile={tile} /> : <span className="block px-3 py-2 text-[12px] text-app-text-muted">{t('chat.analytics.elementTextStart')}</span>}
        </div>
      )
    }
    return (
      <>
        {!tile.hideTitle && <header className="shrink-0 px-2 py-1">{title(tile, 'text-[11px] font-semibold text-app-text-muted')}</header>}
        <div className={`min-h-0 flex-1 px-2 pb-1 ${tile.kind === 'chart' ? 'overflow-hidden' : 'overflow-auto'}`}>
          <TileBody project={project} tile={tile} version={version} height={px.h - (tile.hideTitle ? 10 : TILE_CHROME)} />
        </div>
      </>
    )
  }

  return (
    <div
      ref={page}
      className="dashboard-edit relative"
      style={{ width: AREA.w, height }}
      onPointerDown={(event) => event.target === event.currentTarget && setSelected('')}
      onDragOver={(event) => dragged.current && event.preventDefault()}
      onDrop={(event) => {
        const made = dragged.current
        if (!made) return
        event.preventDefault()
        const spot = at(event, made)
        onDrop(made, spot.x, spot.y)
      }}
    >
      {tiles.length === 0 && <div className="pointer-events-none absolute inset-x-0 top-0 flex h-40 items-center justify-center rounded-[4px] border border-dashed border-[var(--border-strong)] text-xs text-app-text-muted">{t('chat.analytics.dashboardDropHere')}</div>}
      {tiles.map((tile) => {
        const px = live?.id === tile.id ? live.box : toPx(tile)
        return (
          <section
            key={tile.id}
            aria-label={tile.title || t('chat.analytics.elementDivider')}
            tabIndex={0}
            onPointerDown={(event) => take(event, tile, 'move')}
            onFocus={() => setSelected(tile.id)}
            onClick={() => setSelected(tile.id)}
            style={{ position: 'absolute', left: px.x, top: px.y, width: px.w, height: px.h, zIndex: tile.z ?? 0, touchAction: 'none' }}
            className={`group cursor-move select-none ${tileFrame(tile)} !overflow-visible ${hasBorder(tile) ? '' : '!border-dashed !border-app-border-subtle'} ${selected === tile.id ? '!border-solid !border-[var(--accent-primary)]' : ''}`}
          >
            <div className="flex h-full min-h-0 flex-col overflow-hidden">{inside(tile, px)}</div>
            {tools(tile)}
            {selected === tile.id &&
              HANDLES.map(([edges, place]) => <span key={edges} data-handle={edges} onPointerDown={(event) => take(event, tile, edges)} className={`tile-handle ${place}`} />)}
          </section>
        )
      })}
      {live?.guides.x !== undefined && <div className="tile-guide" style={{ left: live.guides.x, top: 0, width: 1, height }} />}
      {live?.guides.y !== undefined && <div className="tile-guide" style={{ top: live.guides.y, left: 0, height: 1, width: AREA.w }} />}
    </div>
  )
}
