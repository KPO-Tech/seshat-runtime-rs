import type { ReactNode } from 'react'
import { CopyButton } from '@renderer/components/ui/CopyButton'
import { Prism as SyntaxHighlighter } from 'react-syntax-highlighter'
import { codeTheme } from '@renderer/lib/codeTheme'
import type { ToolUseBlock } from '@renderer/api/types'
import { diffLines, replacementsOf } from '@renderer/lib/lineDiff'
import { languageForPath } from './helpers'
import { useTranslation } from 'react-i18next'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

const SCROLL_THIN = '[scrollbar-width:thin] [scrollbar-color:var(--border-soft)_transparent] [&::-webkit-scrollbar]:w-1 [&::-webkit-scrollbar]:h-1 [&::-webkit-scrollbar-track]:bg-transparent [&::-webkit-scrollbar-thumb]:bg-app-border-subtle [&::-webkit-scrollbar-thumb]:rounded'

// ─── Backend payload shapes ─────────────────────────────────────────────────
// Mirrors github.com/KPO-Tech/seshat-runtime's edit_file/write_file tool output
// (internal/tools/files/edit/edit.go, .../write/write.go) — note the mixed
// casing is intentional and matches the Go JSON tags exactly: the outer
// metadata map uses snake_case keys, but StructuredPatchHunk is a typed
// struct with its own camelCase tags.
type StructuredPatchHunk = {
  oldStart: number
  oldLines: number
  newStart: number
  newLines: number
  lines: string[]
}

type GitDiffMeta = {
  filename: string
  status: string
  additions: number
  deletions: number
  changes: number
  patch: string
}

type DiffRow = {
  type: 'context' | 'add' | 'del'
  oldLineNo: number | null
  newLineNo: number | null
  text: string
}

function asArray(value: unknown): unknown[] {
  return Array.isArray(value) ? value : []
}

function isStructuredPatchHunk(value: unknown): value is StructuredPatchHunk {
  if (!value || typeof value !== 'object') return false
  const v = value as Record<string, unknown>
  return typeof v.oldStart === 'number' && typeof v.newStart === 'number' && Array.isArray(v.lines)
}

// ─── Parsers (all pure) ──────────────────────────────────────────────────────

function rowsFromHunkLines(lines: string[], oldStart: number, newStart: number): DiffRow[] {
  let oldNo = oldStart
  let newNo = newStart
  const rows: DiffRow[] = []
  for (const raw of lines) {
    const marker = raw.charAt(0)
    const text = raw.slice(1)
    if (marker === '-') {
      rows.push({ type: 'del', oldLineNo: oldNo, newLineNo: null, text })
      oldNo++
    } else if (marker === '+') {
      rows.push({ type: 'add', oldLineNo: null, newLineNo: newNo, text })
      newNo++
    } else {
      rows.push({ type: 'context', oldLineNo: oldNo, newLineNo: newNo, text })
      oldNo++
      newNo++
    }
  }
  return rows
}

function parseStructuredPatch(hunks: StructuredPatchHunk[]): DiffRow[] {
  const rows: DiffRow[] = []
  for (const hunk of hunks) {
    rows.push(...rowsFromHunkLines(hunk.lines, hunk.oldStart, hunk.newStart))
  }
  return rows
}

const HUNK_HEADER_RE = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/

function parseUnifiedDiffText(patch: string): DiffRow[] {
  const rows: DiffRow[] = []
  let oldNo = 0
  let newNo = 0
  for (const line of patch.split('\n')) {
    const header = HUNK_HEADER_RE.exec(line)
    if (header) {
      oldNo = parseInt(header[1], 10)
      newNo = parseInt(header[3], 10)
      continue
    }
    if (line.startsWith('---') || line.startsWith('+++') || line.startsWith('diff ') || line.startsWith('index ')) continue
    if (oldNo === 0 && newNo === 0) continue // before the first hunk header
    const marker = line.charAt(0)
    const text = line.slice(1)
    if (marker === '-') {
      rows.push({ type: 'del', oldLineNo: oldNo, newLineNo: null, text })
      oldNo++
    } else if (marker === '+') {
      rows.push({ type: 'add', oldLineNo: null, newLineNo: newNo, text })
      newNo++
    } else {
      rows.push({ type: 'context', oldLineNo: oldNo, newLineNo: newNo, text })
      oldNo++
      newNo++
    }
  }
  return rows
}

// Stands between the differences of two replacements.
const BETWEEN: DiffRow = { type: 'context', oldLineNo: null, newLineNo: null, text: '⋯' }

type ResolvedDiff = { rows: DiffRow[]; addCount: number; delCount: number }

export function resolveDiffRows(tool: ToolUseBlock): ResolvedDiff | null {
  const metadata = tool._result?.metadata

  const structuredPatchRaw = asArray(metadata?.structured_patch).filter(isStructuredPatchHunk)
  if (structuredPatchRaw.length > 0) {
    const rows = parseStructuredPatch(structuredPatchRaw)
    return summarize(rows)
  }

  const gitDiff = metadata?.git_diff as GitDiffMeta | undefined
  if (gitDiff?.patch) {
    const rows = parseUnifiedDiffText(gitDiff.patch)
    if (rows.length > 0) return summarize(rows)
  }

  // A landed, failed result has no structured_patch/git_diff (the tool never
  // got far enough to produce one) - falling through to the input-based
  // fallback below would render the model's *proposed* content as if it were
  // a successful diff, with nothing but the small status icon to say
  // otherwise. Bail out here so the caller shows the real error instead.
  if (tool._result?.isError) return null

  // Fallback: compute client-side from raw input/original content. Covers
  // the brief window before tool._result has landed, and what edit_file
  // replaced (always present on the input itself), several replacements
  // one after the other.
  const replaced = replacementsOf(tool.input)
  if (replaced.length > 0) {
    return summarize(replaced.flatMap(({ before, after }, index) => (index === 0 ? [] : [BETWEEN]).concat(diffLines(before, after))))
  }
  const oldStr = typeof metadata?.original_file === 'string' ? (metadata.original_file as string) : ''
  const newStr = typeof tool.input.content === 'string' ? tool.input.content : ''
  if (!oldStr && !newStr) return null
  return summarize(diffLines(oldStr, newStr))
}

function summarize(rows: DiffRow[]): ResolvedDiff {
  let addCount = 0
  let delCount = 0
  for (const row of rows) {
    if (row.type === 'add') addCount++
    else if (row.type === 'del') delCount++
  }
  return { rows, addCount, delCount }
}

// ─── Component ────────────────────────────────────────────────────────────

export function DiffView({
  filePath,
  rows,
  addCount,
  delCount,
  expanded,
  wrap = false,
  action,
}: {
  filePath?: string
  rows: DiffRow[]
  addCount: number
  delCount: number
  // Full-page inside Computer/Files: the host already shows the filename in
  // its own header, so this drops its own filename row (keeps the +/- stat,
  // the one thing that row said the host doesn't already) and its 360px cap.
  expanded?: boolean
  // Long lines are carried to the next one where `expanded` would scroll.
  wrap?: boolean
  // A button at the end of the filename row.
  action?: ReactNode
}) {
  const { t } = useTranslation('chat')
  const language = filePath ? languageForPath(filePath) : undefined
  const showFilenameRow = Boolean(filePath) && !expanded

  const copyText = rows
    .map((r) => `${r.type === 'add' ? '+' : r.type === 'del' ? '-' : ' '} ${r.text}`)
    .join('\n')

  return (
    <div className="flex flex-col">
      {showFilenameRow && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-t-lg border border-b-0 border-app-border-subtle bg-[rgba(255,255,255,0.03)] px-[9px] py-1.5">
          <span className="min-w-0 flex-1 truncate font-['JetBrains_Mono','Fira_Code',monospace] text-[11px] text-app-text-muted" title={filePath}>{filePath}</span>
          <span className="flex items-center gap-1.5 font-['JetBrains_Mono','Fira_Code',monospace] text-[10px] font-bold">
            <span className="text-[var(--accent-success)]">+{addCount}</span>
            <span className="text-[var(--accent-danger)]">−{delCount}</span>
          </span>
          {action}
        </div>
      )}
      {expanded && (
        <div className="flex items-center justify-end gap-1.5 pb-1.5 font-['JetBrains_Mono','Fira_Code',monospace] text-[10px] font-bold">
          <span className="text-[var(--accent-success)]">+{addCount}</span>
          <span className="text-[var(--accent-danger)]">−{delCount}</span>
        </div>
      )}
      <div
        className={cx(
          'group relative overflow-auto font-[\'JetBrains_Mono\',\'Fira_Code\',monospace] text-[11.5px] leading-[1.55]',
          expanded ? 'rounded-none border-0 bg-transparent' : 'rounded-lg border border-app-border-subtle bg-[rgba(0,0,0,0.2)] max-h-[360px]',
          showFilenameRow && 'rounded-t-none border-t-0',
          SCROLL_THIN,
        )}
      >
        <CopyButton
          text={copyText}
          label={t('chat.tools.diffView.copyDiff')}
          className="absolute right-1.5 top-1.5 z-[2] flex size-[26px] items-center justify-center rounded-md border border-app-border-subtle bg-[rgba(0,0,0,0.4)] text-app-text-muted opacity-0 transition-opacity duration-150 group-hover:opacity-100 hover:text-app-text"
        />
        {rows.map((row, i) => (
          <div
            key={i}
            className={cx(
              'flex items-start py-0 pr-[7px]',
              row.type === 'del' && 'bg-[rgba(var(--color-error-rgb),0.10)]',
              row.type === 'add' && 'bg-[rgba(var(--color-success-rgb),0.08)]',
            )}
          >
            <span className="w-[34px] shrink-0 select-none pr-1 text-right text-[var(--text-muted)]">{row.oldLineNo ?? ''}</span>
            <span className="w-[34px] shrink-0 select-none pr-1 text-right text-[var(--text-muted)]">{row.newLineNo ?? ''}</span>
            <span className="w-3.5 shrink-0 select-none text-center font-bold" aria-hidden>
              {row.type === 'add' ? '+' : row.type === 'del' ? '−' : ' '}
            </span>
            <span className={cx('min-w-0 flex-1 pl-[3px] text-app-text-secondary', wrap ? 'whitespace-pre-wrap [overflow-wrap:anywhere]' : expanded ? 'whitespace-pre' : 'whitespace-pre-wrap break-all')}>
              {language ? (
                <SyntaxHighlighter
                  language={language}
                  style={codeTheme as any}
                  PreTag="span"
                  CodeTag="span"
                  customStyle={{ background: 'transparent', padding: 0, margin: 0, display: 'inline' }}
                  codeTagProps={{ style: { background: 'transparent', fontFamily: 'inherit', fontSize: 'inherit', whiteSpace: wrap ? 'pre-wrap' : 'pre' } }}
                >
                  {row.text || ' '}
                </SyntaxHighlighter>
              ) : (
                row.text || ' '
              )}
            </span>
          </div>
        ))}
      </div>
    </div>
  )
}
