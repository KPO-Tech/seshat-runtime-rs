import { useCallback, useEffect, useRef, useState } from 'react'
import { Down, Refresh, Right, Search } from '@icon-park/react'
import { FileIcon, FolderIcon } from '@renderer/components/ui/FileIcon'
import { useTranslation } from 'react-i18next'
import type { FileEntry, FileSource, FoundFile } from './fileSource'
import { Decorated, type Decoration } from './decoration'

type Listing = FileEntry[] | 'loading' | 'error'

type Props = {
  source: FileSource
  /** The title over the tree ("Project files", "Skill files"); none where the panel around it already says it. */
  title?: string
  /** Folders set in less: for a narrow column holding a deep tree. */
  compact?: boolean
  selectedPath: string | null
  onOpenFile: (path: string) => void
  /** Changes when the tree must be read again (the folder changed). */
  refreshKey?: number
  /** Gives the refresh button; without it there is none. */
  onRefresh?: () => void
  /** The folders open when the tree is first drawn. */
  initialOpen?: string[]
  /** Told which folders are open, so that a tree drawn again can open them. */
  onOpenChange?: (open: string[]) => void
  /** Said under the results of a search, when it could not look everywhere. */
  searchNote?: string
  /** What marks an entry (its changes): the colour of its name, and a letter or a dot. */
  decorationOf?: (path: string, isDirectory: boolean) => Decoration | undefined
  /** A file to show in the tree: the folders on the way to it are opened when it changes. */
  reveal?: string | null
}

const INDENT = 14

/** The files of a source as a tree that opens by folder, with a search over the names when the source can search. */
export function FileTreeView({ source, title, selectedPath, onOpenFile, refreshKey = 0, onRefresh, initialOpen, onOpenChange, searchNote, decorationOf, reveal, compact = false }: Props) {
  const { t } = useTranslation('files')
  const indent = compact ? 9 : INDENT
  const { root, rootName } = source
  const [listings, setListings] = useState<Record<string, Listing>>({})
  const [open, setOpen] = useState<Record<string, boolean>>(() => Object.fromEntries([root, ...(initialOpen ?? [])].map((path) => [path, true])))
  const [query, setQuery] = useState('')
  const [results, setResults] = useState<FoundFile[] | 'searching' | null>(null)
  const requested = useRef(new Set<string>())

  const load = useCallback(
    (path: string) => {
      if (requested.current.has(path)) return
      requested.current.add(path)
      // A folder read again keeps what it showed until the new answer comes: the tree does not blink.
      setListings((current) => (Array.isArray(current[path]) ? current : { ...current, [path]: 'loading' }))
      source
        .list(path)
        .then((entries) => setListings((current) => ({ ...current, [path]: entries })))
        .catch(() => setListings((current) => ({ ...current, [path]: 'error' })))
    },
    [source]
  )

  // The root, and every folder that was open, are read again when the source or the refresh key changes.
  const read = useRef(source)
  useEffect(() => {
    requested.current = new Set()
    // Another source: nothing of the former one is shown.
    if (read.current !== source) setListings({})
    read.current = source
    setOpen((current) => ({ ...current, [root]: true }))
    load(root)
    for (const path of Object.keys(open)) if (open[path] && path !== root) load(path)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [source, refreshKey])

  // The search waits for a short pause in the typing, and drops an answer that a newer one has replaced.
  useEffect(() => {
    const text = query.trim()
    if (!text || !source.search) {
      setResults(null)
      return
    }
    setResults('searching')
    let current = true
    const timer = window.setTimeout(() => {
      source
        .search?.(text)
        .then((found) => current && setResults(found))
        .catch(() => current && setResults([]))
    }, 250)
    return () => {
      current = false
      window.clearTimeout(timer)
    }
  }, [query, source])

  // The caller's function may be new at each render: only a change of the folders tells it.
  const told = useRef(onOpenChange)
  told.current = onOpenChange
  useEffect(() => {
    told.current?.(Object.keys(open).filter((path) => open[path] && path !== root))
  }, [open, root])

  function toggle(path: string) {
    const willOpen = !open[path]
    setOpen((current) => ({ ...current, [path]: willOpen }))
    if (willOpen) load(path)
  }

  // Every folder on the way to `path` is opened, and `path` too when it is a folder.
  function openWayTo(path: string, itself: boolean) {
    const parts = path.slice(root.length).split(/[\\/]+/).filter(Boolean)
    if (!itself) parts.pop()
    let current = root
    const opened: Record<string, boolean> = {}
    for (const part of parts) {
      current = source.join(current, part)
      opened[current] = true
      load(current)
    }
    setOpen((state) => ({ ...state, ...opened }))
  }

  // A folder found by the search is shown in the tree.
  function showFound(path: string) {
    openWayTo(path, true)
    setQuery('')
  }

  // Only a new file to show opens folders: one the person closed stays closed.
  useEffect(() => {
    if (reveal && reveal.startsWith(root)) openWayTo(reveal, false)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reveal])

  function renderDirectory(path: string, depth: number) {
    const listing = listings[path]
    if (listing === undefined || listing === 'loading') return <div style={{ paddingLeft: 12 + depth * indent }} className="py-1 text-[11.5px] text-[var(--text-muted)]">{t('fileTree.loading')}</div>
    if (listing === 'error') return <div style={{ paddingLeft: 12 + depth * indent }} className="py-1 text-[11.5px] text-[var(--accent-danger)]">{t('fileTree.thisFolderCannotBeRead')}</div>
    if (listing.length === 0) return <div style={{ paddingLeft: 12 + depth * indent }} className="py-1 text-[11.5px] text-[var(--text-muted)]">{t('fileTree.empty')}</div>
    return listing.map((entry) => {
      const entryPath = source.join(path, entry.name)
      if (entry.isDirectory) {
        const isOpen = open[entryPath] === true
        return (
          <div key={entryPath}>
            <button
              type="button"
              onClick={() => toggle(entryPath)}
              aria-expanded={isOpen}
              style={{ paddingLeft: 6 + depth * indent }}
              className="flex w-full cursor-pointer items-center gap-1.5 rounded-md border-0 bg-transparent py-1 pr-2 text-left text-[12.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              <span className="flex size-3.5 shrink-0 items-center justify-center text-[var(--text-muted)]">{isOpen ? <Down size={11} /> : <Right size={11} />}</span>
              <FolderIcon path={entry.name} open={isOpen} size={16} className="shrink-0" />
              <Decorated name={entry.name} decoration={decorationOf?.(entryPath, true)} />
            </button>
            {isOpen && renderDirectory(entryPath, depth + 1)}
          </div>
        )
      }
      const selected = selectedPath === entryPath
      return (
        <button
          key={entryPath}
          type="button"
          onClick={() => onOpenFile(entryPath)}
          title={entry.name}
          style={{ paddingLeft: 6 + depth * indent + 20 }}
          className={`flex w-full cursor-pointer items-center gap-1.5 rounded-md border-0 py-1 pr-2 text-left text-[12.5px] ${selected ? 'bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--text-primary)]' : 'bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'}`}
        >
          <FileIcon path={entry.name} size={16} className="shrink-0" />
          <Decorated name={entry.name} decoration={decorationOf?.(entryPath, false)} />
        </button>
      )
    })
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {(title || onRefresh) && <div className="flex shrink-0 items-center justify-between px-3 pb-2 pt-3">
        <span className="text-[13px] font-semibold text-[var(--text-primary)]">{title}</span>
        {onRefresh && (
          <button type="button" onClick={onRefresh} aria-label={t('fileTree.readTheFilesAgain')} title={t('fileTree.refresh')} className="flex size-6 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]">
            <Refresh size={13} />
          </button>
        )}
      </div>}
      {source.search && (
        <div className={`relative mx-3 shrink-0 ${title || onRefresh ? '' : 'mt-2'}`}>
          <span className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)]">
            <Search size={13} />
          </span>
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t('fileTree.searchFiles')}
            aria-label={t('fileTree.searchTheFiles')}
            className="h-8 w-full rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] pl-8 pr-2 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
          />
        </div>
      )}

      <div className="no-scrollbar mt-2 min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
        {results === null ? (
          <>
            <div className="flex items-center gap-1.5 px-1.5 py-1 text-[12.5px] font-medium text-[var(--text-primary)]">
              <FolderIcon path={rootName} open size={16} className="shrink-0" />
              <span className="truncate">{rootName}</span>
            </div>
            {renderDirectory(root, 0)}
          </>
        ) : results === 'searching' ? (
          <div className="px-3 py-2 text-[12px] text-[var(--text-muted)]">{t('fileTree.searching')}</div>
        ) : results.length === 0 ? (
          <div className="px-3 py-2 text-[12px] text-[var(--text-muted)]">{t('fileTree.noFileOrFolderHas')}</div>
        ) : (
          results.map((found) => (
            <button
              key={found.path}
              type="button"
              onClick={() => (found.isDirectory ? showFound(found.path) : onOpenFile(found.path))}
              title={found.relativePath}
              className="flex w-full cursor-pointer flex-col rounded-md border-0 bg-transparent px-2 py-1 text-left hover:bg-[var(--surface-hover)]"
            >
              <span className="flex items-center gap-1.5 text-[12.5px] text-[var(--text-primary)]">
                {found.isDirectory ? <FolderIcon path={found.name} open={false} size={16} className="shrink-0" /> : <FileIcon path={found.name} size={16} className="shrink-0" />}
                <Decorated name={found.name} decoration={decorationOf?.(found.path, found.isDirectory)} />
              </span>
              <span className="truncate pl-5 font-mono text-[10.5px] text-[var(--text-muted)]">{found.relativePath}</span>
            </button>
          ))
        )}
        {results !== null && searchNote && <div className="px-3 py-2 text-[11.5px] text-[var(--text-muted)]">{searchNote}</div>}
      </div>
    </div>
  )
}
