// A dashboard shown full screen (phase 33, 33.3d): the whole board first, then one tile at a time; Escape leaves.
import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useTranslation } from 'react-i18next'
import { Close, Left, Right } from '@icon-park/react'
import { boardHeight, GAP_PX, onPage, placeStyle, type Board, type Tile } from './dashboardLayout'
import { fitBoard, readingOrder, slidesOf, stepTo } from './presentation'
import { TileCard } from './TileCard'

// The page is read from across a room: everything in it is drawn larger.
const ZOOM = 1.3
const TITLE_PX = 52
const MARGIN_PX = 20

function useWindowSize() {
  const [size, setSize] = useState({ width: window.innerWidth, height: window.innerHeight })
  useEffect(() => {
    const read = () => setSize({ width: window.innerWidth, height: window.innerHeight })
    window.addEventListener('resize', read)
    return () => window.removeEventListener('resize', read)
  }, [])
  return size
}

export function DashboardPresentation({ project, board, name, version, onClose }: { project: string; board: Board; name?: string; version: number; onClose: () => void }) {
  const { t } = useTranslation('chat')
  const root = useRef<HTMLDivElement>(null)
  const [at, setAt] = useState(0)
  const slides = slidesOf(board.tiles, board.pages?.length ?? 1)
  const count = slides.length
  const slide = slides[Math.min(at, count - 1)]
  const one: Tile | undefined = slide.tile
  const tiles = readingOrder(onPage(board.tiles, slide.page))
  const pageName = board.pages?.[slide.page - 1]
  const size = useWindowSize()

  useEffect(() => {
    const element = root.current
    element?.focus()
    // Refused by some hosts: the presentation then fills the window, which is still one.
    void element?.requestFullscreen?.().catch(() => undefined)
    // In full screen Escape is the system's, and only the change of state is told.
    const left = () => !document.fullscreenElement && onClose()
    document.addEventListener('fullscreenchange', left)
    return () => {
      document.removeEventListener('fullscreenchange', left)
      if (document.fullscreenElement === element) void document.exitFullscreen().catch(() => undefined)
    }
    // Entered once, when the presentation opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose()
      else setAt((now) => stepTo(now, event.key, count))
      event.preventDefault()
      event.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [count, onClose])

  // Heights are in the zoomed page's own pixels.
  const rows = Math.max(1, ...tiles.map((tile) => tile.y + tile.h))
  const { zoom, free, row } = fitBoard(size.height, rows, GAP_PX, TITLE_PX + MARGIN_PX, ZOOM)

  const card = (tile: Tile, height: number, figure: string, style?: React.CSSProperties) => (
    <TileCard key={tile.id} project={project} tile={tile} version={version} height={height} figure={figure} style={style} />
  )

  const button = (label: string, onClick: () => void, icon: React.ReactNode, disabled?: boolean) => (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      disabled={disabled}
      className="flex size-8 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-30"
    >
      {icon}
    </button>
  )

  return createPortal(
    <div ref={root} tabIndex={-1} role="dialog" aria-modal="true" aria-label={board.title || name} className={`fixed inset-0 z-[1000] overflow-hidden bg-[var(--surface-root)] text-app-text outline-none ${(board.paper ?? 'white') === 'white' ? 'dashboard-paper-white' : ''}`}>
      <div style={{ zoom, padding: `0 ${MARGIN_PX}px` }}>
        <header className="flex items-center gap-2" style={{ height: TITLE_PX }}>
          <h1 className="m-0 min-w-0 flex-1 truncate text-[18px] font-semibold">{[board.title || name, pageName].filter(Boolean).join(' · ')}</h1>
          <span className="text-[12px] tabular-nums text-app-text-muted">{`${at + 1} / ${count}`}</span>
          {button(t('chat.analytics.presentPrevious'), () => setAt((now) => stepTo(now, 'ArrowLeft', count)), <Left size={16} />, at === 0)}
          {button(t('chat.analytics.presentNext'), () => setAt((now) => stepTo(now, 'ArrowRight', count)), <Right size={16} />, at === count - 1)}
          {button(t('chat.analytics.presentLeave'), onClose, <Close size={16} />)}
        </header>
        {one ? (
          <div className="flex" style={{ height: free }}>
            {card(one, free, 'justify-center text-[120px]', { width: '100%' })}
          </div>
        ) : (
          <div className="relative" style={{ height: boardHeight(tiles, row) }}>
            {tiles.map((tile) =>
              card(tile, tile.h * row + (tile.h - 1) * GAP_PX, 'text-[28px]', placeStyle(tile, row))
            )}
          </div>
        )}
      </div>
    </div>,
    document.body
  )
}
