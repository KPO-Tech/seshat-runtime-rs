// The dashboard, second mode of the right panel (phase 33, 33.3c) and, on a page of its own, a full view (33.11): tiles on a grid, each drawing its own copy of a stored result.
// The full page is always edited; beside a conversation it shows, and is edited on demand. Changes go to a draft, written by "Save".
import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Close, Edit, Magic, MessageOne, PlayOne, Redo, Refresh, Check, Undo } from '@icon-park/react'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { useSessionStore } from '@renderer/stores/session'
import { DASHBOARD_CHANGED, locateBoard, readBoard, recomputeBoard, saveBoard } from './dashboardApi'
import { addTile, boardHeight, freeSpot, GAP_PX, onPage, placeStyle, restack, ROW_PX, type Board, type NewTile, type Paper, type Tile } from './dashboardLayout'
import { DashboardEditGrid, TitleInput } from './DashboardEditGrid'
import { beginDraft, isChanged, keptDrafts, recordStep, redo, undo, type Draft } from './draft'
import { EditPalette } from './EditPalette'
import { DashboardPresentation } from './DashboardPresentation'
import { FormatPane } from './FormatPane'
import { PageCanvas } from './PageCanvas'
import { PageTabs } from './PageTabs'
import { TileCard } from './TileCard'

/** The conversation of a full page: docked at the right, with what edit mode offers. */
export type DockedChat = { open: boolean; setOpen: (open: boolean) => void; title: string; node: React.ReactNode }

// `name` is written on the toolbar when the dashboard has no title. `onUnsaved` is told the key of the draft with changes, `""` when
// there is none. `boardId` holds the panel to one dashboard (the full page), drawn on its page; without it the panel has a selector
// and follows the one that changes. `chat` is the full page's conversation.
export function DashboardPanel({ project, boardId, sessionId, chat, name, onUnsaved }: { project: string; boardId?: string; sessionId?: string; chat?: DockedChat; name?: string; onUnsaved?: (draft: string) => void }) {
  const { t } = useTranslation('chat')
  const [board, setBoard] = useState<Board | null>(null)
  const [error, setError] = useState('')
  const [draft, setDraft] = useState<Draft | null>(null)
  const [busy, setBusy] = useState(false)
  const [version, setVersion] = useState(0)
  const [presenting, setPresenting] = useState(false)
  const [tab, setTab] = useState<'results' | 'elements' | 'format' | 'chat'>('results')
  const [pageChosen, setPage] = useState(1)
  const [selected, setSelected] = useState('')
  // The dashboard chosen in the panel: none is the one changed last.
  const chosen = useRef(boardId)
  const editingRef = useRef(false)
  // Opened from the title bar, the panel knows the conversation only: its folder names the project.
  const folder = useSessionStore((state) => state.sessions.find((session) => session.id === sessionId)?.projectPath ?? '')
  const id = project || board?.project_id || ''
  // The panel says that the agent of its conversation is at work: the tiles only appear once it has finished arranging them.
  const working = useSessionStore((state) => Boolean(sessionId && state.isStreamingBySession[sessionId]))

  const show = useCallback((next: Board) => {
    setBoard(next)
    // A draft with changes left on this dashboard comes back with it; else the full page begins one from what was just read.
    const held = keptDrafts.get(`${next.project_id}/${next.board}`)
    const begun = held && isChanged(held) ? held : boardId && next.board ? beginDraft(next) : (held ?? null)
    if (begun) keptDrafts.set(`${next.project_id}/${next.board}`, begun)
    setDraft(begun)
    setError('')
    setVersion((v) => v + 1)
  }, [boardId])
  const run = useCallback(
    (call: () => Promise<Board>) => {
      setBusy(true)
      call()
        .then(show)
        .catch((failure) => setError(String(failure?.message ?? failure)))
        .finally(() => setBusy(false))
    },
    [show]
  )

  const read = useCallback(() => run(() => (project ? readBoard(project, chosen.current) : locateBoard(folder, chosen.current))), [project, folder, run])

  useEffect(() => {
    if (!project && !folder) return
    const changed = (event: Event) => {
      // While a dashboard is being edited, the panel stays on it.
      if (!boardId && !editingRef.current) chosen.current = (event as CustomEvent<string | undefined>).detail || chosen.current
      read()
    }
    read()
    window.addEventListener(DASHBOARD_CHANGED, changed)
    return () => window.removeEventListener(DASHBOARD_CHANGED, changed)
  }, [project, folder, boardId, read])

  const choose = (next: string) => {
    chosen.current = next
    read()
  }

  const editing = !!draft
  const key = `${board?.project_id}/${board?.board}`
  const changed = !!draft && isChanged(draft)
  // The draft as it is right now: a field left by the same click that saves has written into it before React draws again.
  const latest = useRef(draft)
  latest.current = draft
  const change = useCallback(
    (next: (draft: Draft) => Draft) => {
      if (!latest.current) return
      const made = next(latest.current)
      latest.current = made
      keptDrafts.set(key, made)
      setDraft(made)
    },
    [key]
  )
  useEffect(() => {
    editingRef.current = editing
    if (editing && board) chosen.current = board.board
  }, [editing, board])
  useEffect(() => onUnsaved?.(changed ? key : ''), [changed, key, onUnsaved])
  // Only a draft with changes is worth coming back to.
  useEffect(
    () => () => {
      const held = keptDrafts.get(key)
      if (held && !isChanged(held)) keptDrafts.delete(key)
    },
    [key]
  )

  const edit = () => {
    if (!board) return
    const begun = beginDraft(board)
    keptDrafts.set(key, begun)
    setDraft(begun)
    setTab('results')
  }
  const leave = () => {
    keptDrafts.delete(key)
    setDraft(null)
  }
  const settled = () => {
    ;(document.activeElement as HTMLElement | null)?.blur()
    return latest.current
  }
  const discard = async () => {
    const held = settled()
    if (held && isChanged(held) && !(await confirmAction(t('chat.analytics.dashboardDiscardAsk')))) return
    if (boardId && board) {
      keptDrafts.delete(key)
      setDraft(beginDraft(board))
    } else leave()
    read()
  }
  const save = async (force = false) => {
    const held = settled()
    if (!board || !held) return
    if (!isChanged(held)) return boardId ? undefined : leave()
    setBusy(true)
    try {
      const saved = await saveBoard(id, board.board, held.now.title, held.now.tiles, held.now.pages, held.now.paper, held.base, force)
      if (saved.conflict) {
        if (await confirmAction(t('chat.analytics.dashboardConflict'))) await save(true)
        return
      }
      keptDrafts.delete(key)
      latest.current = null
      show(saved)
    } catch (failure) {
      setError(String((failure as Error)?.message ?? failure))
    } finally {
      setBusy(false)
    }
  }

  const paged = !!boardId
  const shownTiles = draft?.now.tiles ?? board?.tiles ?? []
  /** What is computed again is what is saved: changes are written first. */
  const recompute = async () => {
    if (changed) await save()
    if (!latest.current || !isChanged(latest.current)) run(() => recomputeBoard(id, board?.board ?? ''))
  }
  const dragged = useRef<NewTile | null>(null)
  const pages = draft?.now.pages ?? (board?.pages?.length ? board.pages : [''])
  const page = Math.min(pageChosen, pages.length)
  const here = onPage(shownTiles, page)
  const paper: Paper = draft?.now.paper ?? board?.paper ?? 'white'
  const repaint = (next: Paper) => change((current) => recordStep(current, { ...current.now, paper: next }))
  const showPage = (next: number) => {
    setPage(next)
    setSelected('')
  }
  /** The tiles of the page on screen, changed. */
  const arrange = (next: Tile[]) =>
    change((current) => recordStep(current, { ...current.now, tiles: [...current.now.tiles.filter((tile) => (tile.page ?? 1) !== page), ...next.map((tile) => ({ ...tile, page }))] }))
  const add = (tile: NewTile, x?: number, y?: number) => {
    const made = `new-${crypto.randomUUID()}`
    const spot = x === undefined ? freeSpot(here, tile.w, tile.h) : { x, y: y ?? 0 }
    if (spot) arrange(addTile(here, tile, made, spot.x, spot.y))
    else {
      // The page is full: the tile begins another one.
      change((current) => recordStep(current, { ...current.now, pages: [...current.now.pages, ''], tiles: [...current.now.tiles, { ...tile, id: made, x: 0, y: 0, page: current.now.pages.length + 1 }] }))
      setPage(pages.length + 1)
    }
    setSelected(made)
  }
  const rename = (n: number, name: string) => change((current) => recordStep(current, { ...current.now, pages: current.now.pages.map((old, index) => (index === n - 1 ? name : old)) }))
  const pageEdit = {
    add: () => {
      change((current) => recordStep(current, { ...current.now, pages: [...current.now.pages, ''] }))
      showPage(pages.length + 1)
    },
    rename,
    remove: async (n: number) => {
      if (onPage(latest.current?.now.tiles ?? [], n).length && !(await confirmAction(t('chat.analytics.pageRemoveAsk')))) return
      change((current) =>
        recordStep(current, {
          ...current.now,
          pages: current.now.pages.filter((_, index) => index !== n - 1),
          tiles: current.now.tiles.filter((tile) => (tile.page ?? 1) !== n).map((tile) => ((tile.page ?? 1) > n ? { ...tile, page: (tile.page ?? 1) - 1 } : tile))
        })
      )
      showPage(Math.max(1, n - 1))
    }
  }
  const chosenTile = here.find((tile) => tile.id === selected)
  const format = (made: Partial<Tile>) => arrange(here.map((tile) => (tile.id === selected ? { ...tile, ...made } : tile)))
  const move = (to: number) => {
    if (!chosenTile || to === page) return
    change((current) => {
      const there = onPage(current.now.tiles, to)
      const spot = freeSpot(there, chosenTile.w, chosenTile.h) ?? { x: 0, y: Math.max(0, ...there.map((tile) => tile.y + tile.h)) }
      return recordStep(current, { ...current.now, tiles: current.now.tiles.map((tile) => (tile.id === selected ? { ...tile, ...spot, page: to } : tile)) })
    })
    setPage(to)
  }

  // Ctrl+Z and Ctrl+Y on the draft; in a field they stay the field's own.
  useEffect(() => {
    if (!editing) return
    const onKey = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || (event.target as HTMLElement).closest('input,textarea,[contenteditable]')) return
      const pressed = event.key.toLowerCase()
      if (pressed === 'z' && !event.shiftKey) change(undo)
      else if (pressed === 'y' || (pressed === 'z' && event.shiftKey)) change(redo)
      else return
      event.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [editing, change])

  const propose = () => {
    // The agent is told which dashboard is on screen: without a name it would change the one changed last.
    const which = board?.board ? ` ${t('chat.analytics.dashboardAskBoard', { board: board.board })}` : ''
    if (sessionId) useSessionStore.getState().updateSession(sessionId, { draftPrompt: `${t('chat.analytics.dashboardAsk')}${which}`, draftSend: true })
  }

  const action = (label: string, onClick: () => void, icon: React.ReactNode, pressed?: boolean, disabled?: boolean, lit?: boolean) => (
    <Tooltip label={label}>
      <button
        type="button"
        onClick={onClick}
        disabled={disabled}
        aria-label={label}
        aria-pressed={pressed}
        className={`flex size-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-40 ${pressed || lit ? 'bg-[var(--surface-hover)] text-app-text' : 'text-app-text-muted'}`}
      >
        {icon}
      </button>
    </Tooltip>
  )

  // Outside edit mode the dock holds the conversation only.
  const shown = !draft || (tab === 'chat' && chat?.open) ? 'chat' : tab === 'chat' ? 'results' : tab
  const docked = !!draft || !!chat?.open
  const toggleChat = () => {
    if (!chat) return
    if (chat.open && shown === 'chat') {
      chat.setOpen(false)
      setTab('results')
    } else {
      chat.setOpen(true)
      setTab('chat')
    }
  }
  const dockTab = (value: 'results' | 'elements' | 'format' | 'chat', label: string) => (
    <button
      type="button"
      role="tab"
      aria-selected={shown === value}
      onClick={() => {
        if (value === 'chat') chat?.setOpen(true)
        setTab(value)
      }}
      className={`cursor-pointer border-0 border-b-2 bg-transparent px-2.5 py-2 text-[12px] font-medium ${shown === value ? 'border-[var(--accent-primary)] text-app-text' : 'border-transparent text-app-text-muted'}`}
    >
      {label}
    </button>
  )

  const rows = Math.max(0, ...here.map((tile) => tile.y + tile.h))
  const foot = (trailing?: React.ReactNode) => <PageTabs names={pages} page={page} onPage={showPage} edit={draft ? pageEdit : undefined} trailing={trailing} />
  const tiles = (scale: number) =>
    draft ? (
      <DashboardEditGrid
        project={id}
        key={page}
        tiles={here}
        version={version}
        scale={scale}
        selected={selected}
        onSelect={setSelected}
        onChange={arrange}
        dragged={dragged}
        onDrop={add}
      />
    ) : (
      <div className="relative" style={{ height: boardHeight(here, ROW_PX) }}>
        {here.map((tile) => (
          <TileCard
            key={tile.id}
            project={id}
            tile={tile}
            version={version}
            height={tile.h * ROW_PX + (tile.h - 1) * GAP_PX}
            style={placeStyle(tile, ROW_PX)}
          />
        ))}
        {!draft && board && board.tiles.length === 0 && <div className="p-3 text-xs text-app-text-muted">{t('chat.analytics.dashboardEmpty')}</div>}
      </div>
    )
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className={`flex shrink-0 items-center gap-1 ${paged ? 'border-b border-app-border-subtle px-3 py-1.5' : 'pb-2'}`}>
        {/* The panel's header already says "Dashboard": only a title of its own is written here. */}
        {draft ? (
          <TitleInput
            value={draft.now.title}
            label={t('chat.analytics.dashboardTitle')}
            onChange={(title) => change((current) => recordStep(current, { ...current.now, title: title.trim() }))}
            className="flex-1 py-1 text-[13px] font-semibold"
          />
        ) : !boardId && (board?.boards?.length ?? 0) > 1 ? (
          <div className="min-w-0 flex-1">
            <select
              aria-label={t('chat.analytics.dashboardChoose')}
              value={board?.board}
              onChange={(event) => choose(event.target.value)}
              className="max-w-full cursor-pointer truncate rounded-md border border-app-border-subtle bg-app-surface px-2 py-1 text-[13px] font-semibold text-app-text"
            >
              {board?.boards?.map((other) => (
                <option key={other.board} value={other.board}>
                  {other.title || t('chat.analytics.dashboardUntitled', { board: other.board.slice(1) })}
                </option>
              ))}
            </select>
          </div>
        ) : (
          <span className="min-w-0 flex-1 truncate px-1 text-[13px] font-semibold">{board?.title || name}</span>
        )}
        {draft && (
          <>
            {action(t('chat.analytics.dashboardUndo'), () => change(undo), <Undo size={14} />, undefined, !draft.past.length)}
            {action(t('chat.analytics.dashboardRedo'), () => change(redo), <Redo size={14} />, undefined, !draft.future.length)}
            {/* Both go once all is saved: that is how the page says it. Beside a conversation they also leave edit mode. */}
            {(changed || !paged) && action(t('chat.analytics.dashboardDiscard'), () => void discard(), <Close size={14} />, undefined, busy)}
            {(changed || !paged) && action(t('chat.analytics.dashboardSave'), () => void save(), <Check size={14} />, undefined, busy, changed)}
          </>
        )}
        {(paged || !draft) && (
          <>
            {action(t('chat.analytics.dashboardPresent'), () => setPresenting(true), <PlayOne size={14} />, undefined, !shownTiles.length)}
            {sessionId && action(t('chat.analytics.dashboardPropose'), propose, <Magic size={14} />)}
            {action(t('chat.analytics.dashboardRecompute'), () => void recompute(), <Refresh size={14} />, undefined, busy || !shownTiles.length)}
          </>
        )}
        {!paged && !draft && action(t('chat.analytics.dashboardEdit'), edit, <Edit size={14} />, undefined, !board?.board)}
        {chat && action(t(chat.open ? 'chat.analytics.dashboardHideChat' : 'chat.analytics.dashboardShowChat'), toggleChat, <MessageOne size={14} />, chat.open && shown === 'chat')}
      </div>
      {error && <div className="shrink-0 px-3 py-1 text-xs text-app-text-muted">{error}</div>}
      {board?.problems?.map((problem) => (
        <div key={problem.tile} className="shrink-0 px-1 pb-1 text-xs text-app-text-muted">
          {t('chat.analytics.dashboardProblem', { title: problem.title, message: problem.problem })}
        </div>
      ))}
      {working && (
        <div role="status" className="shrink-0 animate-pulse px-1 pb-2 text-xs text-app-text-muted">
          {t('chat.analytics.dashboardWorking')}
        </div>
      )}
      <div className="flex min-h-0 flex-1">
        {paged ? (
          <div className="min-h-0 min-w-0 flex-1">
            <PageCanvas rows={rows} paper={paper} foot={(scale) => foot(`16:9 · ${Math.round(scale * 100)} %`)}>
              {tiles}
            </PageCanvas>
          </div>
        ) : (
          <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            <div className={`min-h-0 flex-1 overflow-auto ${paper === 'white' ? 'dashboard-paper-white bg-white p-2' : ''}`}>{tiles(1)}</div>
            {pages.length > 1 && foot()}
          </div>
        )}
        {docked && (
          <aside aria-label={shown === 'chat' ? chat?.title : t('chat.analytics.dashboardEdit')} className={`flex shrink-0 flex-col overflow-hidden border-l border-app-border-subtle ${shown === 'chat' ? 'w-[420px] bg-[var(--chat-bg)]' : 'w-[280px]'}`}>
            {draft && (
              <div role="tablist" className="flex shrink-0 border-b border-app-border-subtle bg-[var(--surface-root)]">
                {dockTab('results', t('chat.analytics.paletteResults'))}
                {dockTab('elements', t('chat.analytics.paletteElements'))}
                {dockTab('format', t('chat.analytics.dockFormat'))}
                {chat && dockTab('chat', t('chat.analytics.dashboardDockChat'))}
              </div>
            )}
            {draft && (shown === 'results' || shown === 'elements') && <EditPalette project={id} tab={shown} tiles={draft.now.tiles} onAdd={add} onDragged={(tile) => (dragged.current = tile)} />}
            {draft && shown === 'format' && <FormatPane key={chosenTile?.id} tile={chosenTile} pages={pages} page={page} onChange={format} onMove={move} onPageName={(name) => rename(page, name)} paper={paper} onPaper={repaint} onStack={(to) => arrange(restack(here, selected, to))} />}
            {/* Kept while another tab shows, so that it stays where it was read. */}
            {chat?.open && <div className={shown === 'chat' ? 'flex min-h-0 flex-1 flex-col' : 'hidden'}>{chat.node}</div>}
          </aside>
        )}
      </div>
      {presenting && board && <DashboardPresentation project={id} board={draft ? { ...board, ...draft.now } : board} name={name} version={version} onClose={() => setPresenting(false)} />}
    </div>
  )
}
