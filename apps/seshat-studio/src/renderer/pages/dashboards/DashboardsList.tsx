// The dashboards of every analytics project, as cards or as a list, with what is done to them (phase 33, 33.10a, after Superset's
// dashboard list): search, order, filters, favourites, a new one, rename, duplicate, delete, several at once.
import { useCallback, useEffect, useState } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { ChartHistogram, Copy, DashboardOne, Delete, Down, Edit, ListTwo, More, Plus, Search, SortThree, Star, ViewGridCard } from '@icon-park/react'
import { createBoard, deleteBoard, duplicateBoard, favoriteBoard, listBoards, renameBoard, type BoardProject, type ListedBoard } from '@renderer/analytics/dashboardApi'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { Dropdown, type DropdownItem } from '@renderer/components/ui/Dropdown'
import { IconButton } from '@renderer/components/ui/IconButton'
import { PageTitle } from '@renderer/components/ui/PageTitle'
import { BoardShape } from './BoardShape'
import { useProjectName } from './useProjectName'
import { boardKey, shownBoards, type Filters, type Order } from './boards'

const VIEW_KEY = 'seshat:dashboards-view'
type View = 'cards' | 'list'

// The controls of the Projects and Skills pages, so that the three read as one.
const control = 'flex h-10 shrink-0 cursor-pointer items-center gap-2 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 text-[13px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-40'
const pill = (selected: boolean) =>
  `flex h-9 cursor-pointer items-center gap-2 rounded-full border px-4 text-[13px] font-medium text-[var(--text-primary)] ${selected ? 'border-[var(--border-strong)] bg-[var(--surface-panel)]' : 'border-[var(--border-soft)] bg-transparent hover:bg-[var(--surface-hover)]'}`
const count = 'rounded-full bg-[var(--surface-muted)] px-1.5 py-0.5 text-[11px] leading-none text-[var(--text-muted)]'

export function DashboardsPage() {
  const { t, i18n } = useTranslation('shell')
  const navigate = useNavigate()
  const nameOfFolder = useProjectName()
  const [boards, setBoards] = useState<ListedBoard[] | null>(null)
  const [projects, setProjects] = useState<BoardProject[]>([])
  const [error, setError] = useState('')
  const [filters, setFilters] = useState<Filters>({ search: '', project: '', favorites: false, order: 'recent' })
  const [view, setView] = useState<View>(() => (localStorage.getItem(VIEW_KEY) === 'list' ? 'list' : 'cards'))
  const [renaming, setRenaming] = useState('')
  const [selected, setSelected] = useState<Set<string> | null>(null)

  const load = useCallback(
    () =>
      listBoards()
        .then((found) => {
          setBoards(found.boards)
          setProjects(found.projects)
        })
        .catch((failure) => setError(String(failure?.message ?? failure))),
    []
  )
  useEffect(() => {
    void load()
  }, [load])

  // Every change is followed by a new reading: the page shows what the files hold.
  const act = (change: () => Promise<unknown>) => {
    setError('')
    change()
      .catch((failure) => setError(String(failure?.message ?? failure)))
      .finally(() => void load())
  }

  const titleOf = (board: ListedBoard) => board.title || t('pages.dashboards.untitled', { board: board.board.slice(1) })
  const projectOf = (board: ListedBoard) => nameOfFolder(board.folder)
  const shown = shownBoards(boards ?? [], filters, titleOf, projectOf)
  const open = (board: ListedBoard) => navigate(`/dashboards/${board.project_id}/${board.board}`)
  const day = (seconds: number) => new Date(seconds * 1000).toLocaleDateString(i18n.language)
  const show = (next: View) => {
    setView(next)
    localStorage.setItem(VIEW_KEY, next)
  }

  const create = (project: string) => {
    setError('')
    createBoard(project, '')
      .then((made) => navigate(`/dashboards/${made.project_id}/${made.board}`))
      .catch((failure) => setError(String(failure?.message ?? failure)))
  }
  const remove = async (targets: ListedBoard[]) => {
    const message = targets.length === 1 ? t('pages.dashboards.confirmDelete', { title: titleOf(targets[0]) }) : t('pages.dashboards.confirmDeleteMany', { count: targets.length })
    if (!(await confirmAction(message))) return
    setSelected(null)
    // One after the other: the engine writes one file at a time.
    act(async () => {
      for (const board of targets) await deleteBoard(board.project_id, board.board)
    })
  }
  const toggle = (board: ListedBoard) => {
    const next = new Set(selected)
    if (!next.delete(boardKey(board))) next.add(boardKey(board))
    setSelected(next)
  }
  const menu = (board: ListedBoard): DropdownItem[] => [
    { id: 'rename', label: t('pages.dashboards.rename'), icon: <Edit size={14} />, onSelect: () => setRenaming(boardKey(board)) },
    { id: 'duplicate', label: t('pages.dashboards.duplicate'), icon: <Copy size={14} />, onSelect: () => act(() => duplicateBoard(board.project_id, board.board, t('pages.dashboards.copyOf', { title: titleOf(board) }))) },
    { id: 'delete', label: t('pages.dashboards.delete'), icon: <Delete size={14} />, danger: true, onSelect: () => void remove([board]) }
  ]

  const name = (board: ListedBoard) =>
    renaming === boardKey(board) ? (
      <input
        autoFocus
        aria-label={t('pages.dashboards.rename')}
        defaultValue={titleOf(board)}
        onClick={(event) => event.stopPropagation()}
        onFocus={(event) => event.target.select()}
        onBlur={(event) => {
          const next = event.target.value.trim()
          setRenaming('')
          if (next && next !== titleOf(board)) act(() => renameBoard(board.project_id, board.board, next))
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter') event.currentTarget.blur()
          if (event.key === 'Escape') {
            event.currentTarget.value = titleOf(board)
            event.currentTarget.blur()
          }
        }}
        className="h-8 w-full min-w-0 rounded-lg border border-[var(--accent-primary)] bg-[var(--surface-panel)] px-2.5 text-[13px] text-[var(--text-primary)] outline-none"
      />
    ) : (
      <button type="button" onClick={() => (selected ? toggle(board) : open(board))} className="block w-full cursor-pointer truncate border-0 bg-transparent p-0 text-left text-[14px] font-semibold text-[var(--text-primary)]">
        {titleOf(board)}
      </button>
    )

  const actions = (board: ListedBoard) => (
    <span className="flex shrink-0 items-center">
      <IconButton
        icon={<Star size={14} theme={board.favorite ? 'filled' : 'outline'} />}
        variant="ghost"
        size={28}
        active={board.favorite}
        title={t(board.favorite ? 'pages.dashboards.unfavorite' : 'pages.dashboards.favorite')}
        onClick={() => act(() => favoriteBoard(board.project_id, board.board, !board.favorite))}
      />
      <Dropdown label={t('pages.dashboards.actions')} items={menu(board)} trigger={({ toggle: openMenu }) => <IconButton icon={<More size={14} />} variant="ghost" size={28} title={t('pages.dashboards.actions')} onClick={openMenu} />} />
    </span>
  )

  const check = (board: ListedBoard) =>
    selected && <input type="checkbox" aria-label={t('pages.dashboards.selectOne', { title: titleOf(board) })} checked={selected.has(boardKey(board))} onChange={() => toggle(board)} className="cursor-pointer" />

  const chosen = selected ? (boards ?? []).filter((board) => selected.has(boardKey(board))) : []
  const newButton = (onClick?: () => void) => (
    <button
      type="button"
      onClick={onClick}
      disabled={!projects.length}
      title={projects.length ? undefined : t('pages.dashboards.noProject')}
      className="flex h-9 shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border-0 bg-[var(--accent-primary)] px-4 text-[13px] font-semibold text-app-on-primary hover:opacity-90 disabled:cursor-default disabled:opacity-40"
    >
      <Plus size={15} />
      {t('pages.dashboards.new')}
    </button>
  )
  const creation =
    projects.length > 1 ? (
      <Dropdown
        label={t('pages.dashboards.newIn')}
        items={projects.map((project) => ({ id: project.project_id, label: nameOfFolder(project.folder), onSelect: () => create(project.project_id) }))}
        trigger={({ toggle: openMenu }) => newButton(openMenu)}
      />
    ) : (
      newButton(() => projects[0] && create(projects[0].project_id))
    )

  const choice = (id: Order, label: string): DropdownItem => ({ id, label, checked: filters.order === id, onSelect: () => setFilters({ ...filters, order: id }) })
  const orders = [choice('recent', t('pages.dashboards.sortRecent')), choice('oldest', t('pages.dashboards.sortOldest')), choice('name', t('pages.dashboards.sortName'))]
  const all = boards ?? []
  // Only the projects that hold a dashboard are worth a filter.
  const holding = projects.map((project) => ({ ...project, held: all.filter((board) => board.project_id === project.project_id).length })).filter((project) => project.held)
  const tab = (selected: boolean, label: string, held: number, onClick: () => void, icon?: React.ReactNode, key?: string) => (
    <button key={key ?? label} type="button" aria-pressed={selected} onClick={onClick} className={pill(selected)}>
      {icon}
      {label}
      <span className={count}>{held}</span>
    </button>
  )
  const about = (board: ListedBoard) => (
    <span className="mt-0.5 block truncate text-[12px] text-[var(--text-muted)]">
      {projectOf(board)} · {t('pages.dashboards.tiles', { count: board.tiles.length })} · {day(board.updated)}
    </span>
  )
  const activate = (board: ListedBoard) => (selected ? toggle(board) : open(board))

  return (
    <section className="flex h-full min-h-0 w-full flex-col overflow-hidden px-8 pt-5">
      <header className="flex shrink-0 items-center justify-between gap-4">
        <div className="flex min-w-0 items-center gap-3.5">
          <span className="flex size-12 shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]">
            <DashboardOne theme="filled" size={24} fill="currentColor" />
          </span>
          <div className="min-w-0">
            <PageTitle>{t('pages.dashboards.title')}</PageTitle>
            <p className="m-0 mt-0.5 text-[13px] text-[var(--text-muted)]">{t('pages.dashboards.subtitle')}</p>
          </div>
        </div>
        {creation}
      </header>

      <div className="mt-5 flex shrink-0 items-center gap-2">
        <div className="relative min-w-0 flex-1">
          <span className="pointer-events-none absolute left-3.5 top-1/2 flex -translate-y-1/2 text-[var(--text-muted)]">
            <Search size={16} />
          </span>
          <input
            type="search"
            value={filters.search}
            onChange={(event) => setFilters({ ...filters, search: event.target.value })}
            placeholder={t('pages.dashboards.search')}
            aria-label={t('pages.dashboards.search')}
            className="h-10 w-full rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] pl-10 pr-3 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
          />
        </div>
        <div className="flex h-10 shrink-0 items-center rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1">
          {(['cards', 'list'] as const).map((value) => (
            <button
              key={value}
              type="button"
              aria-pressed={view === value}
              aria-label={t(value === 'cards' ? 'pages.dashboards.viewCards' : 'pages.dashboards.viewList')}
              title={t(value === 'cards' ? 'pages.dashboards.viewCards' : 'pages.dashboards.viewList')}
              onClick={() => show(value)}
              className={`flex size-8 cursor-pointer items-center justify-center rounded-lg border-0 ${view === value ? 'bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'}`}
            >
              {value === 'cards' ? <ViewGridCard size={15} /> : <ListTwo size={15} />}
            </button>
          ))}
        </div>
        <Dropdown
          label={t('pages.dashboards.sort')}
          items={orders}
          trigger={({ toggle: openMenu }) => (
            <button type="button" onClick={openMenu} aria-haspopup="menu" className={control}>
              <SortThree size={14} />
              {orders.find((order) => order.id === filters.order)?.label}
              <Down size={12} />
            </button>
          )}
        />
        <button type="button" onClick={() => setSelected(selected ? null : new Set())} disabled={!all.length} className={control}>
          {t(selected ? 'pages.dashboards.cancelSelect' : 'pages.dashboards.select')}
        </button>
        {selected && (
          <button type="button" onClick={() => void remove(chosen)} disabled={!chosen.length} className={`${control} text-[var(--accent-danger)]`}>
            <Delete size={14} />
            {t('pages.dashboards.deleteSelected', { count: chosen.length })}
          </button>
        )}
      </div>

      <div className="mt-4 flex shrink-0 flex-wrap gap-2">
        {tab(!filters.project && !filters.favorites, t('pages.dashboards.all'), all.length, () => setFilters({ ...filters, project: '', favorites: false }))}
        {tab(filters.favorites, t('pages.dashboards.favorites'), all.filter((board) => board.favorite).length, () => setFilters({ ...filters, favorites: !filters.favorites }), <Star size={14} />)}
        {holding.length > 1 && <span className="mx-1 h-5 w-px self-center bg-[var(--border-soft)]" aria-hidden="true" />}
        {holding.length > 1 &&
          holding.map((project) =>
            tab(filters.project === project.project_id, nameOfFolder(project.folder), project.held, () => setFilters({ ...filters, project: filters.project === project.project_id ? '' : project.project_id }), undefined, project.project_id)
          )}
      </div>

      {error && <p className="mt-3 shrink-0 text-[12.5px] font-semibold text-[var(--accent-danger)]">{error}</p>}

      <div className="no-scrollbar min-h-0 flex-1 overflow-y-auto pb-8 pt-4">
        {boards && shown.length === 0 ? (
          <div className="flex flex-col items-center justify-center gap-1.5 py-24 text-center">
            <ChartHistogram size={24} className="mb-1 text-[var(--text-muted)]" />
            <p className="m-0 max-w-[360px] text-[13px] leading-[1.6] text-[var(--text-muted)]">{t(all.length ? 'pages.dashboards.noMatch' : 'pages.dashboards.empty')}</p>
          </div>
        ) : view === 'cards' ? (
          <ul className="m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(300px,1fr))] gap-3 p-0">
            {shown.map((board) => (
              <li key={boardKey(board)} className="flex flex-col overflow-hidden rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] transition-colors focus-within:border-[var(--accent-primary)] hover:border-[var(--accent-primary)]">
                <BoardShape tiles={board.tiles} label={titleOf(board)} onClick={() => activate(board)} />
                <div className="flex items-center gap-2.5 border-t border-[var(--border-soft)] px-4 py-3">
                  {check(board)}
                  <span className="min-w-0 flex-1">
                    {name(board)}
                    {about(board)}
                  </span>
                  {actions(board)}
                </div>
              </li>
            ))}
          </ul>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {shown.map((board) => (
              <li key={boardKey(board)} className="flex items-center gap-3 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-4 py-2.5 transition-colors hover:border-[var(--accent-primary)]">
                {check(board)}
                <span className="flex size-9 shrink-0 items-center justify-center rounded-xl bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]">
                  <DashboardOne size={18} />
                </span>
                <span className="min-w-0 flex-1">
                  {name(board)}
                  {about(board)}
                </span>
                {actions(board)}
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  )
}
