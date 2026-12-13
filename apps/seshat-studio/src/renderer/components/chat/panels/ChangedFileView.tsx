// One file of a conversation's folder, read beside what changed in it (25.2): bars beside its lines, or its
// differences with the last commit on demand.
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { DiffView } from '@renderer/components/chat/tools/DiffView'
import { FileContentView } from '@renderer/components/files/FileContentView'
import { NotShown } from '@renderer/components/files/fileSource'
import { MarkedCode } from '@renderer/components/files/MarkedCode'
import { diffRows, hunks, wholeRows, type DiffRow, type FileChanges, type PathChange } from '@renderer/lib/folderChanges'
import { fileKindOf } from '@renderer/lib/projectFiles'
import { native } from '@renderer/native'

/** Over this many rows the differences are shown without highlighting. */
const HIGHLIGHT_ROWS = 1_500

type Props = {
  folder: string
  /** The file, as a path of the computer. */
  path: string
  /** Where the panel draws the file's buttons. */
  toolbar: HTMLElement | null
  /** What became of it; none for a file as it was. */
  change?: PathChange
  /** The folder is compared with its last commit: lines can be marked. */
  compared: boolean
  /** Changes when the file must be read again. */
  version: string
  differences: boolean
  onDifferences: (shown: boolean) => void
  wrap: boolean
  onWrap: (wrap: boolean) => void
}

export function ChangedFileView({ folder, path, toolbar, change, compared, version, differences, onDifferences, wrap, onWrap }: Props) {
  const { t } = useTranslation('files')
  const [read, setRead] = useState<{ of: string; changes: FileChanges } | null>(null)
  const kind = change?.kind
  const changedPath = change?.path
  const from = change?.from
  const key = `${folder}\n${changedPath}\n${from}\n${kind}`

  // A new file is marked in the tree alone, and a file as it was has nothing to ask.
  const asks = compared && changedPath !== undefined && kind !== 'new'
  const ask = () => api.post<FileChanges>('/files/diff', { workspace_path: folder, path: changedPath, from })

  useEffect(() => {
    if (!asks) return
    let current = true
    ask()
      .then((changes) => current && setRead({ of: key, changes }))
      .catch(() => current && setRead(null))
    return () => {
      current = false
    }
    // `ask` is made of what `key` holds.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [asks, key, version])

  const changes = asks && read?.of === key ? read.changes : null
  const removed = compared && kind === 'removed'
  const unreadable = changes?.binary ? t('changes.binary') : changes?.too_big ? t('changes.tooBig') : null
  const textual = !['image', 'document'].includes(fileKindOf(path))
  // The system's program is offered for what may not be drawn here.
  const openable = !removed && !textual
  const comparable = compared && kind !== undefined && textual && !unreadable && (kind === 'new' || changes !== null)

  const readText = async (file: string) => {
    if (!removed) return native?.fs?.readTextFile(file) ?? Promise.reject(new Error('unavailable'))
    // A removed file is read as the last commit holds it.
    const kept = await ask().catch((error: unknown) => {
      throw new NotShown(error instanceof Error ? error.message : String(error))
    })
    if (kept.binary) throw new NotShown(t('changes.binary'))
    if (kept.too_big || kept.before === undefined) throw new NotShown(t('changes.tooBig'))
    return kept.before
  }

  function rowsOf(text: string): DiffRow[] {
    if (kind === 'new') return wholeRows(text, 'add')
    if (kind === 'removed') return wholeRows(text, 'del')
    return hunks(diffRows(text, changes?.marks ?? []))
  }

  // The differences of a changed file; for one that cannot be compared line by line, the button says why.
  const differing = compared && kind !== undefined && textual
  const on = comparable && differences
  const marks = changes?.marks

  // Every source is drawn the same way, changed or not, so that its lines are set out alike and carried over alike.
  let renderSource = (text: string, language: string | undefined): React.ReactNode => <MarkedCode content={text} language={language} marks={marks} removed={removed} wrap={wrap} />
  if (on) {
    renderSource = (text) => {
      const rows = rowsOf(text)
      if (rows.length === 0) return <p className="m-0 p-4 text-[12.5px] text-[var(--text-muted)]">{t('changes.noLine')}</p>
      return (
        <div className="p-2">
          <DiffView
            filePath={rows.length > HIGHLIGHT_ROWS ? undefined : path}
            rows={rows}
            addCount={rows.filter((row) => row.type === 'add').length}
            delCount={rows.filter((row) => row.type === 'del').length}
            expanded
            wrap={wrap}
          />
        </div>
      )
    }
  }

  return (
    <FileContentView
      key={`${path} ${removed}`}
      path={path}
      relativePath={path}
      version={version}
      toolbar={toolbar}
      actions={differing ? (
        <button
          type="button"
          aria-pressed={on}
          aria-disabled={!comparable}
          aria-label={t('changes.differences')}
          title={unreadable ?? t('changes.differencesHint')}
          onClick={() => comparable && onDifferences(!differences)}
          className={`flex size-6 shrink-0 items-center justify-center rounded-[6px] border-0 font-mono text-[14px] font-bold leading-none ${on ? 'cursor-pointer bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : comparable ? 'cursor-pointer bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]' : 'cursor-default bg-transparent text-[var(--text-muted)] opacity-50'}`}
        >
          ±
        </button>
      ) : undefined}
      renderSource={renderSource}
      startsOnSource={removed || (marks?.length ?? 0) > 0}
      sourceOnly={on}
      wrap={{ on: wrap, set: onWrap }}
      readText={readText}
      readData={removed ? undefined : (file) => native?.fs?.readImage(file) ?? Promise.reject(new Error('unavailable'))}
      onOpenSystem={openable ? (file) => void native?.openLocalPath?.(file).catch(() => undefined) : undefined}
    />
  )
}
