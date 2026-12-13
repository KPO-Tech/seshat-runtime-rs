// A file's text with what changed beside its lines, as an editor shows it (25.2): a green bar by lines added, a blue
// one by lines replaced, a small red triangle where lines were removed. A click on a blue bar or a triangle shows the
// text there was. A removed file is shown whole as removed.
import { Fragment, useEffect, useMemo, useState, type ReactNode } from 'react'
import { Prism as SyntaxHighlighter } from 'react-syntax-highlighter'
import createElement from 'react-syntax-highlighter/dist/esm/create-element'
import { useTranslation } from 'react-i18next'
import { codeTheme } from '@renderer/lib/codeTheme'
import { lineMarks, linesOf, type LineMark } from '@renderer/lib/folderChanges'

type Props = {
  content: string
  /** The highlighter's language; without one, the text is shown plain. */
  language?: string
  marks?: LineMark[]
  /** Every line is of a file that was removed. */
  removed?: boolean
  /** Long lines are carried to the next one, under their text. */
  wrap?: boolean
}

const NO_MARKS: LineMark[] = []

export function MarkedCode({ content, language, marks = NO_MARKS, removed = false, wrap = false }: Props) {
  const { t } = useTranslation('files')
  const [open, setOpen] = useState<number | null>(null)
  // Other marks: the one that was open may be another's.
  useEffect(() => setOpen(null), [marks])
  const lines = useMemo(() => linesOf(content), [content])
  const places = useMemo(() => lineMarks(marks), [marks])

  /** The text there was, under the lines its mark is beside. */
  const before = (index: number) => (
    <div className="my-0.5 ml-[58px] mr-2 overflow-x-auto rounded-md border border-[color-mix(in_srgb,var(--accent-danger)_35%,transparent)] bg-[color-mix(in_srgb,var(--accent-danger)_10%,transparent)]" role="region" aria-label={t('marks.before')}>
      <div className="px-2.5 pt-1 font-sans text-[10px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">{t('marks.before')}</div>
      <pre className={`m-0 px-2.5 pb-1.5 pt-0.5 font-[inherit] text-[var(--text-secondary)] ${wrap ? 'whitespace-pre-wrap [overflow-wrap:anywhere]' : ''}`}>{linesOf(marks[index].before ?? '').join('\n') || ' '}</pre>
    </div>
  )

  const text = wrap ? 'min-w-0 flex-1 whitespace-pre-wrap [overflow-wrap:anywhere]' : 'whitespace-pre'

  const toggle = (index: number) => setOpen((current) => (current === index ? null : index))

  /** The triangle of lines removed after the line it is drawn on (or before it, at the top of the file). */
  const triangle = (index: number, at: 'top' | 'bottom') => (
    <button
      type="button"
      aria-expanded={open === index}
      aria-label={t('marks.showRemoved', { count: linesOf(marks[index].before ?? '').length })}
      title={t('marks.showRemoved', { count: linesOf(marks[index].before ?? '').length })}
      onClick={() => toggle(index)}
      className={`absolute left-0 z-[1] flex h-[11px] w-[13px] cursor-pointer items-center border-0 bg-transparent p-0 ${at === 'top' ? '-top-[5px]' : '-bottom-[5px]'}`}
    >
      <span aria-hidden className="block h-[9px] w-[8px] bg-[var(--accent-danger)] [clip-path:polygon(0_0,100%_50%,0_100%)]" />
    </button>
  )

  const line = (number: number, code: ReactNode) => {
    const bar = places.bars.get(number)
    const kind = bar === undefined ? null : marks[bar].kind
    const after = places.removed.get(number)
    const above = number === 1 ? places.removed.get(0) : undefined
    // Under the last line of what was replaced, or under the line the removed ones came after.
    const peek = open !== null && (marks[open]?.kind === 'removed' ? marks[open].line === number : marks[open] && marks[open].line + marks[open].lines - 1 === number)
    return (
      <Fragment key={number}>
        {open !== null && above === open && before(open)}
        <div className={`relative flex ${wrap ? '' : 'min-w-max'} ${removed ? 'bg-[color-mix(in_srgb,var(--accent-danger)_12%,transparent)]' : ''}`} data-line={number} data-mark={removed ? 'gone' : (kind ?? undefined)}>
          {removed ? (
            <span aria-hidden className="w-[5px] shrink-0 bg-[var(--accent-danger)]" />
          ) : kind === 'replaced' && bar !== undefined ? (
            <button type="button" aria-expanded={open === bar} aria-label={t('marks.showReplaced', { line: number })} title={t('marks.showReplaced', { line: number })} onClick={() => toggle(bar)} className="w-[5px] shrink-0 cursor-pointer border-0 bg-[var(--accent-info)] p-0 hover:brightness-125" />
          ) : kind === 'added' ? (
            <span aria-label={t('marks.added')} role="img" className="w-[5px] shrink-0 bg-[var(--accent-success)]" />
          ) : (
            <span aria-hidden className="w-[5px] shrink-0" />
          )}
          {above !== undefined && triangle(above, 'top')}
          {after !== undefined && triangle(after, 'bottom')}
          <span aria-hidden className="w-[44px] shrink-0 select-none pr-2.5 text-right text-[var(--text-muted)]">{number}</span>
          <span className={`pr-4 ${text}`}>{code}</span>
        </div>
        {peek && open !== null && before(open)}
      </Fragment>
    )
  }

  const shell = (rows: ReactNode) => <div className="py-2 font-mono text-[11.5px] leading-[1.55] text-[var(--text-secondary)]">{rows}</div>

  // A file emptied still says what it lost.
  if (lines.length === 0) {
    const gone = places.removed.get(0)
    return shell(gone === undefined ? line(1, ' ') : <>{before(gone)}</>)
  }
  if (!language) return shell(lines.map((text, index) => line(index + 1, text || ' ')))
  return shell(
    <SyntaxHighlighter
      language={language}
      style={codeTheme as any}
      PreTag="div"
      CodeTag="div"
      wrapLines
      customStyle={{ margin: 0, padding: 0, background: 'transparent', overflow: 'visible' }}
      codeTagProps={{ style: { fontFamily: 'inherit', whiteSpace: wrap ? 'normal' : 'pre' } }}
      renderer={({ rows, stylesheet, useInlineStyles }) => rows.map((node, index) => line(index + 1, createElement({ node, stylesheet, useInlineStyles, key: `code-${index}` })))}
    >
      {lines.join('\n')}
    </SyntaxHighlighter>
  )
}
