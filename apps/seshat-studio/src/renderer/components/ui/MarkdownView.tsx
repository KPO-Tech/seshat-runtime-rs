import { memo, useEffect, useMemo, useRef, useState, useSyncExternalStore, type ComponentProps, type CSSProperties, type ReactNode } from 'react'
import ReactMarkdown, { type Components } from 'react-markdown'
import { normalizeMathDelimiters, sealOpenFences } from '@renderer/lib/markdownText'
import { splitMarkdownBlocks } from '@renderer/lib/markdownBlocks'
import remarkGfm from 'remark-gfm'
import remarkMath from 'remark-math'
import rehypeRaw from 'rehype-raw'
import rehypeSanitize, { defaultSchema } from 'rehype-sanitize'
import { KatexMath, isMathBlockNode, mathKind } from '@renderer/lib/math'
import { Prism as SyntaxHighlighter } from 'react-syntax-highlighter'
import { codeTheme } from '@renderer/lib/codeTheme'
import 'katex/dist/katex.min.css'
import { openInAppBrowser, shouldOpenInAppBrowser } from '@renderer/lib/openInAppBrowser'
import { openInBrowser } from '@renderer/components/plugins/github/openInBrowser'
import { isRemoteImageSrc, isRenderableImageSrc } from '@renderer/lib/inlineImage'
import { pictureChoice } from '@renderer/lib/pictureSource'
import { getEffectiveTheme, onThemeChange } from '@renderer/lib/theme'
import { diagramColors, drawDiagram, keptDrawing } from '@renderer/lib/mermaidDiagram'
import { citedPages, type MarkdownNode } from '@renderer/lib/markdownLinks'
import type { WebSource } from '@renderer/lib/webSources'
import { WebCitation } from '@renderer/components/sources/WebCitation'
import { RichBlock } from '@renderer/components/chat/richblocks/view/RichBlock'
import { isRichBlockNode } from '@renderer/components/chat/richblocks/view/isRichBlockNode'
import { useTranslation } from 'react-i18next'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

// Short language tags read poorly as headers ("md", "js", "py") - a small
// display-name map for the common ones, falling back to just capitalizing
// whatever Prism's own language id is for anything not listed.
const LANGUAGE_LABELS: Record<string, string> = {
  md: 'Md', markdown: 'Md',
  js: 'JS', jsx: 'JSX', ts: 'TS', tsx: 'TSX', javascript: 'JS', typescript: 'TS',
  py: 'Python', python: 'Python',
  sh: 'Bash', bash: 'Bash', shell: 'Bash', zsh: 'Bash',
  json: 'JSON', yaml: 'YAML', yml: 'YAML', toml: 'TOML',
  html: 'HTML', xml: 'XML', css: 'CSS', scss: 'SCSS', less: 'LESS',
  sql: 'SQL', go: 'Go', rust: 'Rust', rs: 'Rust', java: 'Java', kotlin: 'Kotlin',
  c: 'C', cpp: 'C++', cs: 'C#', php: 'PHP', ruby: 'Ruby', rb: 'Ruby', swift: 'Swift',
  docker: 'Docker', dockerfile: 'Docker', graphql: 'GraphQL', proto: 'Protobuf'
}

function languageLabel(lang: string): string {
  return LANGUAGE_LABELS[lang.toLowerCase()] ?? (lang.charAt(0).toUpperCase() + lang.slice(1))
}

function CopyIcon() {
  return <svg width="12" height="12" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="6" y="6" width="9" height="9" rx="1.5" /><path d="M3.5 11.5V4.5a1 1 0 0 1 1-1h7" /></svg>
}

function CheckIcon() {
  return <svg width="12" height="12" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m4 9 3.5 3.5L14 5.5" /></svg>
}

function ChevronIcon({ collapsed }: { collapsed: boolean }) {
  return (
    <svg
      width="11" height="11" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"
      className={cx('transition-transform duration-150', collapsed ? '-rotate-90' : 'rotate-0')}
    >
      <path d="m5 7 4 4 4-4" />
    </svg>
  )
}

// A fenced ```lang code block - header strip (language tag, collapse
// toggle, copy button) over Prism-highlighted content, instead of a bare
// syntax-highlighted block with no way to collapse or copy it.
function CodeBlock({ language, code }: { language: string; code: string }) {
  const { t } = useTranslation('chat')
  const [collapsed, setCollapsed] = useState(false)
  const [copied, setCopied] = useState(false)

  function copy() {
    void navigator.clipboard.writeText(code)
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1500)
  }

  return (
    <div className="my-4 overflow-hidden rounded-lg border border-[var(--border-soft)] bg-[var(--code-bg)]">
      <div className="flex items-center justify-between border-b border-[var(--border-soft)] bg-white/5 px-2.5 py-1.5">
        <button
          type="button"
          className="inline-flex cursor-pointer items-center gap-1.5 border-0 bg-transparent px-1 py-0.5 text-[11px] font-semibold text-[var(--text-muted)] hover:text-[var(--text-secondary)]"
          onClick={() => setCollapsed((v) => !v)}
          aria-expanded={!collapsed}
        >
          <ChevronIcon collapsed={collapsed} />
          <span>{languageLabel(language)}</span>
        </button>
        <button
          type="button"
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-1 text-[11px] text-[var(--text-muted)] transition-colors hover:border-[var(--border-strong)] hover:bg-[var(--surface-muted)] hover:text-[var(--text-primary)]"
          onClick={copy}
        >
          {copied ? <CheckIcon /> : <CopyIcon />}
          <span>{copied ? t('ui.markdownView.copied') : t('ui.markdownView.copy')}</span>
        </button>
      </div>
      {!collapsed && (
        <SyntaxHighlighter
          style={codeTheme as any}
          language={language}
          PreTag="div"
          customStyle={CODE_BLOCK_STYLE}
        >
          {code}
        </SyntaxHighlighter>
      )}
    </div>
  )
}

const CODE_BLOCK_STYLE = {
  margin: 0,
  padding: '12px 14px',
  fontSize: '12.5px',
  lineHeight: 1.6,
  background: 'transparent',
  borderRadius: 0
}

// The time between two drawings of a diagram whose text is still streaming.
const DIAGRAM_REDRAW_MS = 300

// Renders a ```mermaid fenced block as an inline diagram, with the app's look (see lib/mermaidDiagram), and while the
// answer streams: drawn again as the block grows, the last good drawing kept until the next text parses. mermaid is
// loaded only once a diagram appears.
function MermaidBlock({ code, streaming = false }: { code: string; streaming?: boolean }) {
  const { t } = useTranslation('chat')
  // A change of theme draws the diagram again with the new colours.
  const scheme = useSyncExternalStore(onThemeChange, getEffectiveTheme, () => 'dark' as const)
  // A drawing already made (the message built again at the end of its stream) shows at once.
  const [svg, setSvg] = useState<string | null>(() => keptDrawing(code, diagramColors()) ?? null)
  const [error, setError] = useState<string | null>(null)
  const lastDrawn = useRef(0)

  useEffect(() => {
    let cancelled = false
    const colors = diagramColors()
    const ready = keptDrawing(code, colors)
    if (ready) {
      setSvg(ready)
      setError(null)
      return
    }
    const wait = streaming ? Math.max(0, DIAGRAM_REDRAW_MS - (Date.now() - lastDrawn.current)) : 0
    const timer = window.setTimeout(() => {
      lastDrawn.current = Date.now()
      void drawDiagram(code, colors, !streaming).then((drawing) => {
        if (cancelled || drawing === null) return
        if ('svg' in drawing) {
          setSvg(drawing.svg)
          setError(null)
        } else {
          setError(drawing.error)
        }
      })
    }, wait)
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [code, streaming, scheme])

  if (error && !streaming) {
    return (
      <div className="my-4 flex flex-col items-stretch gap-1.5 overflow-x-auto">
        <div className="text-[12px] text-[var(--accent-danger)]">{t('ui.markdownView.diagramFailed', { error })}</div>
        <pre className="m-0 overflow-x-auto rounded-md bg-[var(--surface-muted)] p-2.5 text-[12px]">{code}</pre>
      </div>
    )
  }
  if (!svg) {
    // Until the first drawing, the text as it comes, so the answer does not look stuck.
    return (
      <div className="my-4 flex flex-col gap-1.5 overflow-x-auto">
        <div className="text-[12px] text-[var(--text-muted)]">{t('ui.markdownView.renderingDiagram')}</div>
        {streaming && <pre className="m-0 overflow-x-auto rounded-md bg-[var(--surface-muted)] p-2.5 text-[12px] text-[var(--text-secondary)]">{code}</pre>}
      </div>
    )
  }
  // svg is mermaid's own sanitized output (securityLevel 'strict', see lib/mermaidDiagram), not raw model text.
  return <div className="my-4 flex justify-center overflow-x-auto [&_svg]:max-w-full" dangerouslySetInnerHTML={{ __html: svg }} />
}

// Renders a ```chart fenced block (a JSON Chart.js config: {type, data,
// options}) as an interactive chart - JSON.parse can't execute code, so
// this is exactly as safe as mermaid's text-based diagram syntax: the model
// supplies a declarative spec, never arbitrary script. Chart.js is loaded
// lazily, same rationale as mermaid.
function ChartBlock({ code }: { code: string }) {
  const { t } = useTranslation('chat')
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    let chartInstance: { destroy: () => void } | null = null
    setError(null)

    let config: { type?: string; data?: unknown; options?: Record<string, unknown> }
    try {
      config = JSON.parse(code)
    } catch {
      setError(t('ui.markdownView.invalidChartJson'))
      return
    }
    if (!config.type || !config.data) {
      setError(t('ui.markdownView.chartConfigNeedsAType'))
      return
    }

    import('chart.js/auto').then(({ default: Chart }) => {
      if (cancelled || !canvasRef.current) return
      const isLight = document.documentElement.getAttribute('data-color-scheme') === 'light'
      const tickColor = isLight ? '#44403c' : '#d6d3d1'
      const gridColor = isLight ? 'rgba(0,0,0,0.08)' : 'rgba(255,255,255,0.08)'
      // The chart type/shape only exists at runtime (parsed from the
      // model's JSON output) - Chart.js's constructor overloads need a
      // statically-known `type` to pick the right config shape, which
      // doesn't apply here by design, hence the escape hatch.
      chartInstance = new Chart(canvasRef.current, {
        type: config.type,
        data: config.data,
        options: {
          responsive: true,
          maintainAspectRatio: false,
          color: tickColor,
          plugins: { legend: { labels: { color: tickColor } } },
          scales: config.type === 'pie' || config.type === 'doughnut' ? undefined : {
            x: { ticks: { color: tickColor }, grid: { color: gridColor } },
            y: { ticks: { color: tickColor }, grid: { color: gridColor } }
          },
          ...config.options
        }
      } as unknown as ConstructorParameters<typeof Chart>[1])
    }).catch((err) => {
      if (!cancelled) setError(err instanceof Error ? err.message : 'Failed to render chart')
    })

    return () => {
      cancelled = true
      chartInstance?.destroy()
    }
  }, [code])

  if (error) {
    return (
      <div className="my-4 flex flex-col gap-1.5">
        <div className="text-[12px] text-[var(--accent-danger)]">{t('ui.markdownView.chartFailed', { error })}</div>
        <pre className="m-0 overflow-x-auto rounded-md bg-[var(--surface-muted)] p-2.5 text-[12px]">{code}</pre>
      </div>
    )
  }
  return (
    <div className="relative my-4 h-80">
      <canvas ref={canvasRef} />
    </div>
  )
}

// A remote image is the one markdown construct that makes the renderer fetch a
// third-party URL on its own, exposing the user's IP and the existence of the
// conversation to whoever hosts it. Message text is model output, and model
// output may be influenced by untrusted content pulled in earlier, so only
// inline data URLs are drawn. Anything else becomes a chip the user has to
// click, and that click routes through the app browser like any other link.
function RemoteImageChip({ src, alt, sessionId, untrusted }: { src: string; alt?: string; sessionId?: string; untrusted?: boolean }) {
  const { t } = useTranslation('chat')
  const remote = isRemoteImageSrc(src)

  return (
    <span className="my-3 inline-flex max-w-full items-center gap-2 rounded-md border border-app-border-subtle bg-app-surface px-2 py-1.5 text-xs text-app-text-muted">
      <span className="min-w-0 truncate text-app-text-secondary">{alt?.trim() || t('ui.markdownView.image')}</span>
      <span className="min-w-0 flex-1 truncate font-mono text-[10px]" title={src}>{src}</span>
      {remote && (
        <button
          type="button"
          className="shrink-0 cursor-pointer rounded-[5px] border-0 bg-transparent px-1 text-xs font-semibold text-[var(--accent-text)] hover:underline"
          onClick={() => (untrusted ? void openInBrowser(src) : openInAppBrowser(src, sessionId))}
        >
          {t('ui.markdownView.open')}
        </button>
      )}
    </span>
  )
}

/** A picture of the page's own folder (a relative path): the page asks for it to be read, since no file address is drawn as it is. */
function LocalImage({ src, alt, width, height, load }: { src: string; alt?: string; width?: number | string; height?: number | string; load: (src: string) => Promise<string> }) {
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let current = true
    setUrl(null)
    setFailed(false)
    load(src).then((value) => current && setUrl(value)).catch(() => current && setFailed(true))
    return () => {
      current = false
    }
  }, [src, load])
  if (failed) return <span className="text-[var(--text-muted)]">{alt ?? ''}</span>
  if (!url) return <span className="inline-block min-h-4 min-w-4" aria-hidden="true" />
  return <img src={url} alt={alt ?? ''} width={width} height={height} className="inline-block max-w-full rounded-md" />
}

/** A <picture> of the page's folder: the image for the theme on screen (see pictureSource.ts), read like any other picture of the folder. */
function ThemedPicture({ node, load, children }: { node?: unknown; load?: (src: string) => Promise<string>; children?: ReactNode }) {
  const scheme = useSyncExternalStore(onThemeChange, getEffectiveTheme, () => 'dark' as const)
  const choice = load ? pictureChoice(node as Parameters<typeof pictureChoice>[0], scheme) : null
  // An address with a scheme (http, data, file) is left to the plain img, which decides what to draw of it.
  if (!load || !choice || /^[a-z][a-z0-9+.-]*:/i.test(choice.src)) return <>{children}</>
  return <LocalImage src={choice.src} alt={choice.alt} width={choice.width} height={choice.height} load={load} />
}

// What a page may hold of HTML, as on GitHub: the layout tags and their usual attributes, no script, style, frame or event handler, and
// the classes kept for the code and formulas the markdown itself draws.
const DOCUMENT_SCHEMA = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    code: [['className', /^(language-|math-)/]]
  }
}
const DOCUMENT_REHYPE_PLUGINS = [rehypeRaw, [rehypeSanitize, DOCUMENT_SCHEMA]] as NonNullable<ComponentProps<typeof ReactMarkdown>['rehypePlugins']>

/** The `align` attribute that HTML pages put on a paragraph or a heading, as a style. */
function alignStyle(align: unknown): CSSProperties | undefined {
  return align === 'center' || align === 'right' || align === 'left' ? { textAlign: align } : undefined
}

type Props = {
  children: string
  className?: string
  streaming?: boolean
  sessionId?: string
  /** Whether `$` signs write formulas (an answer's); off for what a person typed, shown as typed. */
  math?: boolean
  /** "chat" (default) is the compact size of messages and side panels; "document" is the larger one of a page read on its own. */
  variant?: 'chat' | 'document'
  /** The pages the agent consulted for this answer: a link to one of them is drawn as a citation. */
  sources?: WebSource[]
  /** Draws a link of its own, such as a citation chip, in place of the plain link: return null to leave the link as it is. */
  renderLink?: (href: string | undefined) => ReactNode
  /** Reads a picture the page names by a relative path (the page of a file in a folder): without it, only data URLs are drawn. */
  imageLoader?: (src: string) => Promise<string>
  /**
   * Text written by others (an issue, a comment): no formula, component, chart or diagram is drawn from it, its HTML is
   * sanitized, and a web address opens in the person's own browser; any other link does nothing.
   */
  untrusted?: boolean
}

const VARIANT_CLASS: Record<NonNullable<Props['variant']>, string> = {
  chat: 'text-[length:var(--chat-font-size)] leading-[1.72]',
  document: 'text-[14px] leading-7'
}


type CodeProps = {
  inline?: boolean
  className?: string
  children?: ReactNode
}

const REMARK_PLUGINS = [remarkGfm, remarkMath]
const PLAIN_REMARK_PLUGINS = [remarkGfm]

type MarkdownBlockProps = {
  text: string
  components: Components
  remarkPlugins: ComponentProps<typeof ReactMarkdown>['remarkPlugins']
  rehypePlugins: ComponentProps<typeof ReactMarkdown>['rehypePlugins']
}

// One block of an answer being written. Memoized on its text: the blocks above the one that grows keep the same text, so a token parses
// and draws only the last block instead of the whole answer.
const MarkdownBlock = memo(function MarkdownBlock({ text, components, remarkPlugins, rehypePlugins }: MarkdownBlockProps) {
  return (
    <ReactMarkdown remarkPlugins={remarkPlugins} rehypePlugins={rehypePlugins} components={components}>
      {text}
    </ReactMarkdown>
  )
})

export function MarkdownView({ children, className, streaming = false, sessionId, math: formulas = true, variant = 'chat', sources, renderLink, imageLoader, untrusted = false }: Props) {
  const math = formulas && !untrusted
  const sealed = streaming ? sealOpenFences(children) : children
  const content = math ? normalizeMathDelimiters(sealed) : sealed
  const remarkPlugins = math ? REMARK_PLUGINS : PLAIN_REMARK_PLUGINS
  // The pages consulted are kept by value: a new array with the same addresses must not rebuild the components below mid-stream.
  const sourcesKey = sources?.map((source) => source.url).join('|') ?? ''
  const consulted = useMemo<WebSource[]>(() => sources ?? [], [sourcesKey])

  // react-markdown uses the identity of each entry here as the React element
  // type for that tag. A fresh object literal (recreated on every keystroke
  // of a streaming message) means a fresh function identity per entry, so
  // React treats every paragraph/table/code block as a brand-new component
  // type on every single token and fully unmounts+remounts it instead of
  // patching it in place - on a long streaming message with code blocks or
  // tables, that's a lot of pointless DOM teardown/rebuild, and it's a likely
  // contributor to streaming looking "chunky" independent of how paced the
  // incoming text itself is. Memoizing keeps identity stable across renders
  // (streaming/sessionId barely change), so already-rendered blocks are
  // updated in place like any other React content.
  const markdownComponents = useMemo<Components>(() => ({
          code({ inline, className, children, ...props }: CodeProps) {
            const kind = mathKind(className)
            if (kind) return <KatexMath tex={String(children).replace(/\n$/, '')} display={kind === 'display'} />
            const match = /language-(\w+)/.exec(className || '')
            if (!inline && !untrusted && /(^|\s)language-seshat-ui(\s|$)/.test(className || '')) {
              const code = String(children).replace(/\n$/, '')
              return <RichBlock code={code} streaming={streaming} fallback={<CodeBlock language="seshat-ui" code={code} />} renderLink={renderLink} />
            }
            if (!inline && !untrusted && match?.[1] === 'mermaid') {
              // Drawn while the answer streams too (see MermaidBlock).
              return <MermaidBlock code={String(children).replace(/\n$/, '')} streaming={streaming} />
            }
            if (!inline && match && !streaming) {
              const code = String(children).replace(/\n$/, '')
              if (match[1] === 'chart' && !untrusted) {
                return <ChartBlock code={code} />
              }
              return <CodeBlock language={match[1]} code={code} />
            }
            return (
              <code
                className={cx(
                  inline
                    ? 'rounded-[3px] bg-[var(--surface-muted)] px-[3px] py-0.5 font-mono text-[0.9em]'
                    : 'font-mono text-[0.9em]',
                  className
                )}
                {...props}
              >
                {children}
              </code>
            )
          },
          // The pages a paragraph or item cites by its links come as one small chip at its end.
          p({ node, children, align }: { node?: unknown; children?: ReactNode; align?: string }) {
            const cited = citedPages(node as MarkdownNode | undefined, consulted)
            return (
              <p className="mb-4 last:mb-0" style={alignStyle(align)}>
                {children}
                {cited.length > 0 && <WebCitation sources={cited} sessionId={sessionId} />}
              </p>
            )
          },
          pre({ node, children }: { node?: unknown; children?: ReactNode }) {
            // A seshat-ui block draws components, which a pre would set in monospace, on one line, and clip.
            if (isRichBlockNode(node) || isMathBlockNode(node)) return <>{children}</>
            return <pre className="my-4 overflow-hidden rounded-md">{children}</pre>
          },
          table({ children }) {
            return (
              <div className="my-4 overflow-x-auto">
                <table className="w-full border-collapse">{children}</table>
              </div>
            )
          },
          th({ children }) {
            return <th className="border-b border-[var(--border-strong)] px-3 py-2.5 text-left font-semibold">{children}</th>
          },
          td({ children }) {
            return <td className="border-b border-[var(--border-soft)] px-3 py-3 text-left align-top">{children}</td>
          },
          ul({ children }) {
            return <ul className="mb-4 list-disc pl-6">{children}</ul>
          },
          ol({ children }) {
            return <ol className="mb-4 list-decimal pl-6">{children}</ol>
          },
          li({ node, children }: { node?: unknown; children?: ReactNode }) {
            const tree = node as MarkdownNode | undefined
            // An item whose text sits in a paragraph of its own already gets its chip from that paragraph.
            const ownText = !tree?.children?.some((child) => child.tagName === 'p')
            const cited = ownText ? citedPages(tree, consulted) : []
            return (
              <li className="mb-2 pl-1 last:mb-0">
                {children}
                {cited.length > 0 && <WebCitation sources={cited} sessionId={sessionId} />}
              </li>
            )
          },
          h1({ children, align }: { children?: ReactNode; align?: string }) {
            return <h1 style={alignStyle(align)} className="mb-4 mt-8 text-[1.55em] leading-tight font-semibold text-[var(--text-primary)]">{children}</h1>
          },
          h2({ children, align }: { children?: ReactNode; align?: string }) {
            return <h2 style={alignStyle(align)} className="mb-3 mt-7 text-[1.3em] leading-tight font-semibold text-[var(--text-primary)]">{children}</h2>
          },
          h3({ children, align }: { children?: ReactNode; align?: string }) {
            return <h3 style={alignStyle(align)} className="mb-2 mt-6 text-[1.12em] leading-snug font-semibold text-[var(--text-primary)]">{children}</h3>
          },
          blockquote({ children }) {
            return <blockquote className="my-4 border-l-4 border-[var(--accent-primary)] pl-3 text-[var(--text-secondary)]">{children}</blockquote>
          },
          // A browser would pick a <source> by itself and read its address against the app: the picture is chosen above instead, so a
          // <source> draws nothing and the <img> inside the picture is what remains when no source applies.
          picture({ node, children }: { node?: unknown; children?: ReactNode }) {
            return <ThemedPicture node={node} load={imageLoader}>{children}</ThemedPicture>
          },
          source() {
            return null
          },
          // See RemoteImageChip: no <img> reaches the DOM except a data URL.
          img({ src, alt, width, height }: any) {
            const url = typeof src === 'string' ? src : ''
            if (isRenderableImageSrc(url)) {
              return <img src={url} alt={alt ?? ''} className="my-3 max-w-full rounded-md border border-app-border-subtle" />
            }
            if (!url) return <span className="text-app-text-muted">{alt ?? ''}</span>
            // A picture of the folder is read by the page, and drawn as written (its width, no frame): a logo or a screenshot.
            if (imageLoader && !isRemoteImageSrc(url) && !/^[a-z][a-z0-9+.-]*:/i.test(url)) return <LocalImage src={url} alt={alt} width={width} height={height} load={imageLoader} />
            return <RemoteImageChip src={url} alt={alt} sessionId={sessionId} untrusted={untrusted} />
          },
          // Plain markdown links otherwise render as a bare <a href> with no
          // target/onClick - in a desktop webview that's a same-frame top-level
          // navigation, replacing the whole app UI with the linked page
          // instead of opening it anywhere sensible. Route through the
          // built-in browser panel instead.
          a({ href, children, ...props }: { href?: string; children?: ReactNode }) {
            const custom = renderLink?.(href)
            if (custom) return <>{custom}</>
            return (
              <a
                href={href}
                target="_blank"
                rel="noreferrer"
                className="text-[var(--accent-text)] underline decoration-[var(--accent-primary)]/40 underline-offset-2 hover:decoration-[var(--accent-primary)]"
                {...props}
                onClick={(event) => {
                  if (untrusted) {
                    event.preventDefault()
                    if (href && /^https?:\/\//i.test(href)) void openInBrowser(href)
                    return
                  }
                  if (!shouldOpenInAppBrowser(event, href)) return
                  event.preventDefault()
                  if (href) openInAppBrowser(href, sessionId)
                }}
              >
                {children}
              </a>
            )
          }
        }), [streaming, sessionId, consulted, renderLink, imageLoader, untrusted])

  // While the text streams it is parsed block by block (see MarkdownBlock); once complete, as one document, so what needs the whole of it
  // (a link reference, a footnote) is drawn right.
  const blocks = useMemo(() => (streaming ? splitMarkdownBlocks(content) : null), [streaming, content])
  // What others wrote may hold HTML, as on GitHub: it is drawn sanitized.
  const rehypePlugins = variant === 'document' || untrusted ? DOCUMENT_REHYPE_PLUGINS : undefined

  if (blocks) {
    return (
      <div className={cx(VARIANT_CLASS[variant], 'text-[var(--text-primary)]', className)}>
        {blocks.map((block, index) => (
          <MarkdownBlock key={index} text={block} components={markdownComponents} remarkPlugins={remarkPlugins} rehypePlugins={rehypePlugins} />
        ))}
      </div>
    )
  }

  return (
    <div className={cx(VARIANT_CLASS[variant], 'text-[var(--text-primary)]', className)}>
      <ReactMarkdown
        // The formulas are drawn while the answer streams: remark-math finds the closed ones, and KatexMath keeps what it typeset by
        // formula, so a token only costs the formula it completes. Prism still waits for the message to be complete (see `code`).
        remarkPlugins={remarkPlugins}
        rehypePlugins={rehypePlugins}
        components={markdownComponents}
      >
        {content}
      </ReactMarkdown>
    </div>
  )
}
