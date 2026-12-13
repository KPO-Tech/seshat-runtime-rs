import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Code, FolderOpen } from '@icon-park/react'
import { CopyButton } from '@renderer/components/ui/CopyButton'
import { CodeBox } from '@renderer/components/chat/tools/common'
import { WordWrapIcon } from '@renderer/components/ui/WordWrapIcon'
import { languageForPath } from '@renderer/components/chat/tools/helpers'
import { DocxPreviewPanel } from '@renderer/components/chat/panels/DocxPreviewPanel'
import { PDFViewerPanel } from '@renderer/components/chat/panels/PDFViewerPanel'
import { PptxPreviewPanel } from '@renderer/components/chat/panels/PptxPreviewPanel'
import { XlsxPreviewPanel } from '@renderer/components/chat/panels/XlsxPreviewPanel'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { parseNotebook, type Notebook } from '@renderer/lib/notebook'
import { documentViewerOf, extensionOf, fileKindOf, parseDelimited, resolveRelativePath } from '@renderer/lib/projectFiles'
import { useTranslation } from 'react-i18next'
import { NotShown } from './fileSource'
import { splitFrontmatter } from './frontmatter'
import { NotebookView } from './NotebookView'

/** Over this many characters a file is shown without highlighting. */
const HIGHLIGHT_UP_TO = 150_000

type Loaded =
  // Nothing was read: a sentence stands in for the file (a document no viewer takes, a picture without a reader).
  | { state: 'none' }
  | { state: 'loading' }
  | { state: 'error'; message: string }
  | { state: 'text'; text: string }
  | { state: 'image'; src: string }

type Props = {
  path: string
  /** The path shown under the name, relative to the folder the files come from. */
  relativePath: string
  /** Reads a text file; rejects with an Error whose message tells why it cannot be shown (too large, not text). */
  readText: (path: string) => Promise<string>
  /** Reads a file as an address a picture or a viewer can show (a PDF, a Word file, a presentation, a sheet);
   *  without it, those are not drawn. */
  readData?: (path: string) => Promise<string>
  /** Gives the button that opens the file with the program of the system. */
  onOpenSystem?: (path: string) => void
  /** Gives the button that copies the path. */
  copyPath?: boolean
  /** Shows the YAML front matter of a markdown file as its own block (a skill's SKILL.md). */
  frontmatter?: boolean
  /** A file written by others (a repository read on GitHub): its markdown is drawn as untrusted. */
  untrusted?: boolean
  /** Changes when the file must be read again; what is shown stays until the new text comes. */
  version?: string | number
  /** Given, the viewer has no header of its own: its buttons, small, are drawn in this element of the panel around
   *  it (null while it is not there yet). */
  toolbar?: HTMLElement | null
  /** Buttons drawn before the viewer's own. */
  actions?: ReactNode
  /** Draws the text of the file in place of the code view (its changes beside its lines). */
  renderSource?: (text: string, language: string | undefined) => ReactNode
  /** A page, a notebook or a table opens on its source (it carries changes). */
  startsOnSource?: boolean
  /** Only the source is shown (its differences are asked for). */
  sourceOnly?: boolean
  /** With a toolbar, gives the button that carries long lines to the next one, where the source is shown. */
  wrap?: { on: boolean; set: (on: boolean) => void }
}

// The messages of the IPC that reads a file of the computer, told in words of the interface.
const KNOWN_ERRORS: Array<[fragment: string, key: string]> = [
  ['File is too large to preview', 'files:fileViewer.tooLarge'],
  ['File does not look like text', 'files:fileViewer.notText'],
  ['Picture is too large to preview', 'files:fileViewer.pictureTooLarge']
]

function Table({ text, delimiter }: { text: string; delimiter: string }) {
  const { t } = useTranslation('files')
  const { rows, truncated } = useMemo(() => parseDelimited(text, delimiter), [text, delimiter])
  if (rows.length === 0) return <div className="p-6 text-[13px] text-[var(--text-muted)]">{t('fileViewer.thisFileIsEmpty')}</div>
  const [head, ...body] = rows
  return (
    <div className="px-4 py-3">
      <div className="overflow-auto rounded-lg border border-[var(--border-soft)]">
        <table className="w-full border-collapse text-left text-[12px]">
          <thead className="sticky top-0 bg-[var(--surface-muted)]">
            <tr>
              {head.map((cell, index) => (
                <th key={index} className="whitespace-nowrap border-b border-[var(--border-soft)] px-3 py-1.5 font-semibold text-[var(--text-primary)]">
                  {cell}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {body.map((row, rowIndex) => (
              <tr key={rowIndex} className="border-b border-[var(--border-soft)] last:border-b-0">
                {row.map((cell, index) => (
                  <td key={index} className="max-w-[320px] truncate px-3 py-1 text-[var(--text-secondary)]" title={cell}>
                    {cell}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {truncated && <p className="m-0 mt-2 text-[11.5px] text-[var(--text-muted)]">{t('fileViewer.firstRows', { rows: rows.length })}</p>}
    </div>
  )
}

/** A file to read: Markdown drawn, code highlighted, notebooks laid out, tables and pictures, and a PDF or an Office document
 *  by the chat's own viewer. Nothing here changes a file. */
export function FileContentView({ path, relativePath, readText, readData, onOpenSystem, copyPath = false, frontmatter = false, untrusted = false, version, toolbar, actions, renderSource, startsOnSource = false, sourceOnly = false, wrap }: Props) {
  const { t } = useTranslation('files')
  const kind = fileKindOf(path)
  // A PDF or an Office document, and the chat's viewer that draws it; none for the older formats.
  const viewer = kind === 'document' && readData ? documentViewerOf(path) : null
  const [loaded, setLoaded] = useState<Loaded>({ state: 'loading' })
  // What the person chose between the file drawn and its source; without a choice, the source when it carries changes.
  const [chosen, setSource] = useState<boolean | null>(null)
  const source = sourceOnly || (chosen ?? startsOnSource)
  // The readers are kept apart from the effect: a new function with each render of the page must not read the file again.
  const readers = useRef({ readText, readData })
  readers.current = { readText, readData }

  const explain = useCallback(
    (error: unknown): string => {
      if (error instanceof NotShown) return error.message
      const text = error instanceof Error ? error.message : ''
      for (const [fragment, key] of KNOWN_ERRORS) if (text.includes(fragment)) return t(key)
      return t('fileViewer.couldNotRead')
    },
    [t]
  )

  // The file whose text is shown: read again, it is not said to be loading.
  const shown = useRef('')
  useEffect(() => {
    let current = true
    const again = shown.current === path
    shown.current = path
    if (!again) setSource(null)
    const { readText: text, readData: data } = readers.current
    // A document is drawn by its viewer (or not at all) and a picture needs its bytes: none of them is read as text here.
    if (kind === 'document' || (kind === 'image' && !data)) {
      setLoaded({ state: 'none' })
      return
    }
    if (!again) setLoaded({ state: 'loading' })
    const read = kind === 'image' && data ? data(path).then((src) => ({ state: 'image' as const, src })) : text(path).then((content) => ({ state: 'text' as const, text: content }))
    read.then((result) => current && setLoaded(result)).catch((error) => current && setLoaded({ state: 'error', message: explain(error) }))
    return () => {
      current = false
    }
  }, [path, kind, explain, version])

  const notebook = useMemo<Notebook | Error | null>(() => {
    if (kind !== 'notebook' || loaded.state !== 'text') return null
    try {
      return parseNotebook(loaded.text)
    } catch (error) {
      return error instanceof Error ? error : new Error(t('fileViewer.notebookUnreadable'))
    }
  }, [kind, loaded, t])

  // The pictures a page names by a relative path are read from its folder.
  const imageLoader = useCallback(
    (target: string) => {
      const read = readers.current.readData
      return read ? read(resolveRelativePath(path, target)) : Promise.reject(new Error('unavailable'))
    },
    [path]
  )

  const name = path.split(/[\\/]/).pop() ?? path
  const message = (text: string) => <div className="flex h-full items-center justify-center p-8 text-center text-[13px] text-[var(--text-muted)]">{text}</div>

  const notDrawn = () =>
    message(onOpenSystem ? t('fileViewer.notDrawnOpen', { type: extensionOf(path).toUpperCase() }) : t('fileViewer.notDrawn', { type: extensionOf(path).toUpperCase() }))

  function body() {
    if (kind === 'document' && viewer && readData) {
      // The chat's own viewers, handed this file's bytes: the same pages the chat draws a document on.
      const load = () => readData(path)
      if (viewer === 'pdf') return <PDFViewerPanel key={path} load={load} filename={name} />
      if (viewer === 'docx') return <DocxPreviewPanel key={path} load={load} filename={name} />
      if (viewer === 'pptx') return <PptxPreviewPanel key={path} load={load} filename={name} />
      return <XlsxPreviewPanel key={path} load={load} filename={name} />
    }
    if (loaded.state === 'none') return notDrawn()
    if (loaded.state === 'loading') return message(t('fileViewer.loading'))
    if (loaded.state === 'error') return message(loaded.message)
    if (loaded.state === 'image') return <div className="flex min-h-full items-center justify-center p-6"><img src={loaded.src} alt={name} className="max-h-full max-w-full rounded-md bg-[var(--surface-muted)] object-contain" /></div>
    if (loaded.state !== 'text') return null
    // The new line that ends a file is not a line of it: it would show as an empty last line.
    const text = loaded.text.replace(/\r?\n$/, '')
    // Highlighting a very long file would hold the page.
    const highlighted = (language: string | undefined) => (text.length > HIGHLIGHT_UP_TO ? undefined : language)
    // With changes to show, the source of a file is drawn by who knows them.
    if (renderSource && (kind === 'code' || kind === 'text' || source)) return renderSource(loaded.text, highlighted(languageForPath(path)))
    switch (kind) {
      case 'markdown': {
        if (source) return <CodeBox content={text || ' '} language={highlighted('markdown')} lineNumbers expanded bare />
        const parts = frontmatter ? splitFrontmatter(loaded.text) : { frontmatter: '', body: loaded.text }
        return (
          <div className="mx-auto max-w-[860px] px-6 py-5">
            {parts.frontmatter && <pre className="mb-5 whitespace-pre-wrap break-words rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-4 py-3 font-mono text-[12px] leading-5 text-[var(--text-secondary)]">{parts.frontmatter}</pre>}
            <MarkdownView variant="document" untrusted={untrusted} imageLoader={readData ? imageLoader : undefined}>{parts.body}</MarkdownView>
          </div>
        )
      }
      case 'notebook':
        if (notebook instanceof Error) return message(notebook.message)
        return notebook ? <NotebookView notebook={notebook} untrusted={untrusted} /> : null
      case 'table':
        return <Table text={loaded.text} delimiter={extensionOf(path) === 'tsv' ? '\t' : ','} />
      case 'code':
        return <CodeBox content={text || ' '} language={highlighted(languageForPath(path))} lineNumbers expanded bare />
      default:
        return <CodeBox content={text || ' '} lineNumbers expanded bare />
    }
  }

  // A page, a notebook or a table is read drawn or as its source.
  const twoWays = !sourceOnly && (kind === 'markdown' || (renderSource !== undefined && (kind === 'notebook' || kind === 'table'))) && loaded.state === 'text'
  const showsSource = loaded.state === 'text' && (kind === 'code' || kind === 'text' || source)
  const small = (on: boolean) => `flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-[6px] border-0 ${on ? 'bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'}`

  if (toolbar !== undefined) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {toolbar && createPortal(
          <>
            {actions}
            {wrap && showsSource && (
              <button type="button" aria-pressed={wrap.on} aria-label={t('fileViewer.wrap')} title={t('fileViewer.wrap')} onClick={() => wrap.set(!wrap.on)} className={small(wrap.on)}>
                <WordWrapIcon />
              </button>
            )}
            {twoWays && (
              <button type="button" aria-pressed={source} aria-label={t('fileViewer.source')} title={t('fileViewer.source')} onClick={() => setSource(!source)} className={small(source)}>
                <Code size={13} />
              </button>
            )}
            {onOpenSystem && (
              <button type="button" aria-label={t('fileViewer.open')} title={t('fileViewer.open')} onClick={() => onOpenSystem(path)} className={small(false)}>
                <FolderOpen size={13} />
              </button>
            )}
          </>,
          toolbar,
        )}
        <div className="min-h-0 flex-1 overflow-auto">{body()}</div>
      </div>
    )
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-[var(--border-soft)] px-4 py-2">
        <div className="min-w-0 flex-1">
          <div className="truncate text-[13px] font-semibold text-[var(--text-primary)]" title={name}>
            {name}
          </div>
          <div className="truncate font-mono text-[10.5px] text-[var(--text-muted)]" title={path}>
            {relativePath}
          </div>
        </div>
        {actions}
        {twoWays && (
          <div className="flex rounded-lg border border-[var(--border-soft)] p-0.5 text-[11.5px]" role="group" aria-label={t('fileViewer.view')}>
            {([false, true] as const).map((value) => (
              <button
                key={String(value)}
                type="button"
                aria-pressed={source === value}
                onClick={() => setSource(value)}
                className={`cursor-pointer rounded-md border-0 px-2 py-0.5 ${source === value ? 'bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'}`}
              >
                {value ? t('fileViewer.source') : t('fileViewer.preview')}
              </button>
            ))}
          </div>
        )}
        {copyPath && (
          <CopyButton text={path} label={t('fileViewer.copyThePath')} className="flex size-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]" size={13} withTitle />
        )}
        {onOpenSystem && (
          <button type="button" onClick={() => onOpenSystem(path)} className="flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-soft)] bg-transparent px-2 text-[11.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
            <FolderOpen size={13} />
            {t('fileViewer.open')}
          </button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto">{body()}</div>
    </div>
  )
}
