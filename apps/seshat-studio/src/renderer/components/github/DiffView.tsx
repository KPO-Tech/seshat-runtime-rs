// The files a change touches, each with its patch, unified or side by side.
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { ChangedFile } from './githubRead'
import { parsePatch, sideBySide, type DiffLine } from './diff'
import { usePanelPrefs, type Layout } from './panelPrefs'
import { Chips, MUTED, Note } from './parts'

/** Files whose patch is longer than this start folded. */
const FOLD_OVER = 400

const TINT: Record<string, string> = {
  add: 'bg-[rgba(63,185,80,0.16)]',
  del: 'bg-[rgba(248,81,73,0.16)]',
}
const NUMBER = 'w-10 select-none px-1 text-right align-top text-[var(--text-muted)]'
const CODE = 'whitespace-pre-wrap break-all px-2 align-top'

function Unified({ lines }: { lines: DiffLine[] }) {
  return (
    <table className="w-full table-fixed border-collapse font-mono text-[11.5px] leading-[17px]">
      <colgroup><col className="w-10" /><col className="w-10" /><col /></colgroup>
      <tbody>
        {lines.map((line, index) => line.kind === 'hunk' || line.kind === 'note' ? (
          <tr key={index} className="bg-[var(--surface-muted)] text-[var(--text-muted)]"><td colSpan={3} className={CODE}>{line.text}</td></tr>
        ) : (
          <tr key={index} className={TINT[line.kind]}>
            <td className={NUMBER}>{line.before}</td>
            <td className={NUMBER}>{line.after}</td>
            <td className={CODE}>{line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '}{line.text}</td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}

function Split({ lines }: { lines: DiffLine[] }) {
  const rows = useMemo(() => sideBySide(lines), [lines])
  const half = (line: DiffLine | undefined, number: number | undefined) => (
    <>
      <td className={NUMBER}>{number}</td>
      <td className={`${CODE} ${line ? (TINT[line.kind] ?? '') : 'bg-[var(--surface-muted)]'}`}>{line?.text}</td>
    </>
  )
  return (
    <table className="w-full table-fixed border-collapse font-mono text-[11.5px] leading-[17px]">
      <colgroup><col className="w-10" /><col /><col className="w-10" /><col /></colgroup>
      <tbody>
        {rows.map((row, index) => row.kind === 'pair' ? (
          <tr key={index}>{half(row.left, row.left?.before)}{half(row.right, row.right?.after)}</tr>
        ) : (
          <tr key={index} className="bg-[var(--surface-muted)] text-[var(--text-muted)]"><td colSpan={4} className={CODE}>{row.text}</td></tr>
        ))}
      </tbody>
    </table>
  )
}

export function Patch({ patch, layout = 'unified' }: { patch: string; layout?: Layout }) {
  const lines = useMemo(() => parsePatch(patch), [patch])
  return layout === 'split' ? <Split lines={lines} /> : <Unified lines={lines} />
}

function FileDiff({ file, layout, startOpen }: { file: ChangedFile; layout: Layout; startOpen: boolean }) {
  const { t } = useTranslation('github')
  const [open, setOpen] = useState(startOpen)
  return (
    <div className="mb-2 overflow-hidden rounded-[8px] border border-[var(--border-soft)]">
      <button type="button" aria-expanded={open} className="flex w-full cursor-pointer items-center gap-2 border-0 bg-[var(--surface-muted)] px-2 py-1.5 text-left text-[12px] text-[var(--text-primary)]" onClick={() => setOpen((v) => !v)}>
        <span className="w-3 text-[var(--text-muted)]">{open ? '▾' : '▸'}</span>
        <span className="min-w-0 flex-1 break-all font-mono">
          {file.previous_filename ? `${file.previous_filename} → ${file.filename}` : file.filename}
        </span>
        {file.status !== 'modified' && <span className={MUTED}>{t(`files.status.${file.status}`, { defaultValue: file.status })}</span>}
        <span className="font-mono text-[11px] text-[var(--accent-success,#3fb950)]">+{file.additions}</span>
        <span className="font-mono text-[11px] text-[var(--accent-danger)]">−{file.deletions}</span>
      </button>
      {open && (file.patch ? <div className="overflow-x-auto"><Patch patch={file.patch} layout={layout} /></div> : <Note>{t('files.noPatch')}</Note>)}
    </div>
  )
}

export function DiffFiles({ files, truncated }: { files: ChangedFile[]; truncated?: boolean }) {
  const { t } = useTranslation('github')
  const layout = usePanelPrefs((state) => state.layout)
  const setLayout = usePanelPrefs((state) => state.setLayout)
  if (!files.length) return <Note>{t('files.none')}</Note>
  const added = files.reduce((sum, file) => sum + file.additions, 0)
  const removed = files.reduce((sum, file) => sum + file.deletions, 0)
  let shown = 0
  return (
    <div className="px-3 py-2">
      <div className="mb-2 flex items-center justify-between gap-2">
        <span className={MUTED}>{t('files.summary', { count: files.length, added, removed })}</span>
        <Chips chosen={layout} onChoose={setLayout} options={[{ id: 'unified', label: t('files.unified') }, { id: 'split', label: t('files.split') }]} />
      </div>
      {files.map((file) => {
        // Open from the top until the page would hold too many lines at once.
        shown += file.additions + file.deletions
        return <FileDiff key={file.filename} file={file} layout={layout} startOpen={shown <= FOLD_OVER} />
      })}
      {truncated && <Note>{t('truncated')}</Note>}
    </div>
  )
}
