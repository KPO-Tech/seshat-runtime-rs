// What a `seshat-ui` block becomes when the reader copies the answer: plain Markdown that reads anywhere.
// Every component has a rule; one without a rule still gives its texts and its children, so nothing is lost.
import { parseUi, isNode } from './parseUi'
import type { UiNode } from './types'

type Props = Record<string, unknown>

const str = (v: unknown): string => (typeof v === 'string' ? v : typeof v === 'number' ? String(v) : '')
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
const nodes = (v: unknown): UiNode[] => list(v).filter(isNode)
const oneLine = (s: string): string => s.replace(/\s*\n\s*/g, ' ').trim()
const cellText = (s: string): string => oneLine(s).replace(/\|/g, '\\|')
const indent = (s: string, by = '  '): string => s.split('\n').map((l) => (l ? by + l : l)).join('\n')

/** Texts a component without its own rule may carry, in the order a reader meets them. */
const TEXT_KEYS = ['title', 'label', 'text', 'name', 'subtitle', 'caption', 'body', 'note', 'description', 'value', 'primary']

function cell(value: unknown): string {
  if (isNode(value)) {
    const p = value.props
    if (value.name === 'Cell') return cell(p.content)
    if (value.name === 'Item') return [str(p.label), str(p.caption)].filter(Boolean).join(' – ')
    if (value.name === 'Badge') return str(p.text)
    return str(p.label) || str(p.text) || str(p.title)
  }
  return str(value)
}

function table(p: Props): string {
  const heads: string[] = []
  for (const col of nodes(p.columns)) {
    if (col.name === 'ColGroup') for (const c of nodes(col.props.columns)) heads.push(`${str(col.props.label)} / ${str(c.props.label)}`)
    else heads.push(str(col.props.label))
  }
  const width = Math.max(heads.length, 1)
  const lines: string[] = []
  const caption = str(p.caption)
  if (caption) lines.push(`**${oneLine(caption)}**`, '')
  const row = (cells: string[]) => `| ${Array.from({ length: width }, (_, i) => cellText(cells[i] ?? '')).join(' | ')} |`
  lines.push(row(heads), row(heads.map(() => '---')))
  const extra: string[] = []
  for (const r of list(p.rows)) {
    if (isNode(r) && r.name === 'Row') {
      const cells = list(r.props.cells).map(cell)
      const kind = str(r.props.kind)
      if (kind === 'header') continue
      if (kind === 'section') lines.push(row([`**${cells.join(' ')}**`]))
      else if (kind === 'total') lines.push(row(cells.map((c) => (c ? `**${c}**` : c))))
      else lines.push(row(cells))
    } else {
      lines.push(row(list(r).map(cell)))
    }
  }
  return [...lines, ...extra].join('\n')
}

function simpleTable(heads: string[], rows: string[][]): string {
  const row = (cells: string[]) => `| ${cells.map(cellText).join(' | ')} |`
  return [row(heads), row(heads.map(() => '---')), ...rows.map(row)].join('\n')
}

function chart(n: UiNode): string {
  const p = n.props
  const title = str(p.title)
  const head = title ? `**${oneLine(title)}**\n\n` : ''
  const unit = str(p.unit)
  if (n.name === 'PieChart') {
    const labels = list(p.labels).map(str)
    return head + simpleTable(['', unit || 'Value'], list(p.values).map((v, i) => [labels[i] ?? '', str(v)]))
  }
  if (n.name === 'ScatterChart') {
    const rows = nodes(p.series).flatMap((s) => list(s.props.points).map((pt) => [str(s.props.name), str(list(pt)[0]), str(list(pt)[1])]))
    return head + simpleTable(['Series', str(p.xLabel) || 'x', str(p.yLabel) || 'y'], rows)
  }
  if (n.name === 'Histogram') return head + `Values: ${list(p.values).map(str).join(', ')}`
  if (n.name === 'Heatmap') {
    const cols = list(p.cols).map(str)
    const rows = list(p.rows).map(str)
    return head + simpleTable(['', ...cols], list(p.values).map((r, i) => [rows[i] ?? '', ...list(r).map(str)]))
  }
  const labels = list(p.labels).map(str)
  const series = nodes(p.series)
  return head + simpleTable([str(p.xLabel), ...series.map((s) => str(s.props.name) + (unit ? ` (${unit})` : ''))], labels.map((l, i) => [l, ...series.map((s) => str(list(s.props.values)[i]))]))
}

function bullets(items: string[]): string {
  return items.filter(Boolean).map((i) => `- ${i}`).join('\n')
}

const STATUS_MARK: Record<string, string> = { todo: '☐', running: '⏳', done: '✅', failed: '❌' }
const withStatus = (label: string, status: unknown): string => (STATUS_MARK[str(status)] ? `${STATUS_MARK[str(status)]} ${label}` : label)

const TONE_LABEL: Record<string, string> = { warning: 'Warning', danger: 'Warning', success: 'Note', info: 'Note' }

/** The label of every element a Flow may point at, by the name of its statement. */
function collectIds(n: UiNode, into: Map<string, string>): void {
  if (n.id) into.set(n.id, str(n.props.title) || str(n.props.label) || n.id)
  for (const key of Object.keys(n.props)) for (const c of nodes(n.props[key])) collectIds(c, into)
  for (const c of [n.props.child]) if (isNode(c)) collectIds(c, into)
}

function architecture(n: UiNode, depth: number, ids: Map<string, string>): string {
  const out: string[] = []
  for (const c of nodes(n.props.children)) {
    if (c.name === 'Panel') {
      const title = str(c.props.title)
      const inner = architecture(c, depth + 1, ids)
      out.push(title ? `- **${oneLine(title)}**${inner ? '\n' + indent(inner) : ''}` : inner)
    } else if (c.name === 'Item') {
      out.push(`- ${withStatus([oneLine(str(c.props.label)), oneLine(str(c.props.caption))].filter(Boolean).join(' – '), c.props.status)}`)
    } else {
      out.push(block(c))
    }
  }
  return out.filter(Boolean).join('\n')
}

function block(n: UiNode, ids: Map<string, string> = new Map()): string {
  const p = n.props
  const children = (key = 'children') => nodes(p[key]).map((c) => block(c, ids)).filter(Boolean)
  switch (n.name) {
    case 'Stack':
    case 'Grid':
    case 'Tab':
      return (n.name === 'Tab' ? [`**${oneLine(str(p.label))}**`, ...children()] : children()).join('\n\n')
    case 'Tabs':
    case 'Accordion':
      return children(n.name === 'Tabs' ? 'tabs' : 'items').join('\n\n')
    case 'Card': {
      const title = str(p.title)
      return [title ? `**${oneLine(title)}**` : '', ...children()].filter(Boolean).join('\n\n')
    }
    case 'Section':
      return [`### ${oneLine(str(p.title))}`, ...children()].join('\n\n')
    case 'Separator':
      return '---'
    case 'Heading':
      return `${'#'.repeat(Math.min(Math.max(Number(p.level) || 3, 1), 6))} ${oneLine(str(p.text))}`
    case 'Markdown':
      return str(p.text)
    case 'Live':
      return str(p.text)
    case 'Callout': {
      const body = str(p.body)
      const title = oneLine(str(p.title))
      const label = TONE_LABEL[str(p.tone)] ?? 'Note'
      return `> **${label}${title ? ` – ${title}` : ''}**${body ? '\n>\n' + body.split('\n').map((l) => `> ${l}`).join('\n') : ''}`
    }
    case 'Badge':
      return `\`${str(p.text)}\``
    case 'Quote':
      return `> ${oneLine(str(p.text))}${str(p.source) ? `\n>\n> — ${oneLine(str(p.source))}` : ''}`
    case 'Table':
      return table(p)
    case 'Metric': {
      const delta = str(p.delta)
      const arrow = p.trend === 'up' ? '↑' : p.trend === 'down' ? '↓' : ''
      return `- **${oneLine(str(p.label))}**: ${str(p.value)}${delta ? ` (${arrow}${delta})` : ''}${str(p.note) ? ` – ${oneLine(str(p.note))}` : ''}`
    }
    case 'MetricRow': {
      const ms = nodes(p.metrics)
      const row = (f: (m: UiNode) => string) => ms.map((m) => cellText(f(m)))
      return simpleTable(
        row((m) => str(m.props.label)),
        [row((m) => `${str(m.props.value)}${str(m.props.delta) ? ` (${m.props.trend === 'up' ? '↑' : m.props.trend === 'down' ? '↓' : ''}${str(m.props.delta)})` : ''}`)]
      )
    }
    case 'Timeline':
      return bullets(nodes(p.items).map((i) => `${str(i.props.when) ? `**${oneLine(str(i.props.when))}** – ` : ''}${oneLine(str(i.props.title))}${str(i.props.body) ? `: ${oneLine(str(i.props.body))}` : ''}`))
    case 'KeyValues':
      return bullets(nodes(p.pairs).map((i) => `**${oneLine(str(i.props.key))}**: ${cell(i.props.value)}`))
    case 'Steps':
      return nodes(p.items).map((s, i) => `${i + 1}. ${oneLine(str(s.props.title))}${str(s.props.body) ? ` – ${oneLine(str(s.props.body))}` : ''}`).join('\n')
    case 'Checklist':
      return nodes(p.items).map((c) => `- [${c.props.done ? 'x' : ' '}] ${oneLine(str(c.props.text))}`).join('\n')
    case 'ProsCons':
      return [str(p.title) ? `**${oneLine(str(p.title))}**` : '', '**Pros**', bullets(list(p.pros).map(str)), '**Cons**', bullets(list(p.cons).map(str))].filter(Boolean).join('\n\n')
    case 'Link':
      return `[${oneLine(str(p.label))}](${str(p.url)})`
    case 'SourceList':
    case 'SourcePills':
      return bullets(nodes(p.sources).map((s) => (str(s.props.url) ? `[${oneLine(str(s.props.title))}](${str(s.props.url)})` : oneLine(str(s.props.title) || str(s.props.path)))))
    case 'FileRef':
      return `\`${str(p.path)}${p.line ? `:${str(p.line)}` : ''}\``
    case 'Citation':
      return `> ${oneLine(str(p.quote) || str(p.label))}\n>\n> — ${oneLine(str(p.source))}${p.page ? `, p. ${str(p.page)}` : ''}`
    case 'Diagram': {
      const label = new Map(nodes(p.nodes).map((x) => [str(x.props.id), str(x.props.title)]))
      const edges = nodes(p.edges).map((e) => `${label.get(str(e.props.from)) ?? str(e.props.from)} → ${label.get(str(e.props.to)) ?? str(e.props.to)}${str(e.props.label) ? ` (${oneLine(str(e.props.label))})` : ''}`)
      return [bullets(nodes(p.nodes).map((x) => `${oneLine(str(x.props.title))}${str(x.props.subtitle) ? ` – ${oneLine(str(x.props.subtitle))}` : ''}`)), edges.length ? '**Links**\n\n' + bullets(edges) : ''].filter(Boolean).join('\n\n')
    }
    case 'Architecture': {
      collectIds(n, ids)
      const flows = nodes(p.flows).map((f) => `${ids.get(str(f.props.from)) ?? str(f.props.from)} ${f.props.both ? '↔' : '→'} ${ids.get(str(f.props.to)) ?? str(f.props.to)}${str(f.props.label) ? ` (${oneLine(str(f.props.label))})` : ''}`)
      return [str(p.title) ? `**${oneLine(str(p.title))}**` : '', architecture(n, 0, ids), flows.length ? '**Flows**\n\n' + bullets(flows) : ''].filter(Boolean).join('\n\n')
    }
    case 'Panel':
    case 'Item':
      return architecture({ ...n, props: { children: [n] } }, 0, ids)
    case 'BarChart':
    case 'LineChart':
    case 'AreaChart':
    case 'PieChart':
    case 'ScatterChart':
    case 'Histogram':
    case 'Heatmap':
      return chart(n)
    case 'Button':
    case 'Choices':
    case 'Form':
    case 'Quiz':
    case 'Flashcards':
      return n.name === 'Choices' ? bullets(nodes(p.options).map((c) => oneLine(str(c.props.label)))) : ''
    default:
      return generic(n, ids)
  }
}

/** A component with no rule of its own: its texts, then what it holds, as a list. */
function generic(n: UiNode, ids: Map<string, string>): string {
  const texts = TEXT_KEYS.map((k) => oneLine(str(n.props[k]))).filter(Boolean)
  const inner = Object.keys(n.props)
    .flatMap((k) => nodes(n.props[k]))
    .map((c) => block(c, ids))
    .filter(Boolean)
  if (inner.length === 0) return texts.length ? `- ${texts.join(' – ')}` : ''
  const head = texts.length ? `**${texts[0]}**${texts.length > 1 ? ' – ' + texts.slice(1).join(' – ') : ''}\n\n` : ''
  return head + inner.map((s) => (s.startsWith('-') || s.startsWith('|') ? s : `- ${s.replace(/\n/g, '\n  ')}`)).join('\n')
}

/** The Markdown of a complete `seshat-ui` block, or null when it holds nothing drawable. */
export function uiToMarkdown(code: string): string | null {
  const { root } = parseUi(code, { streaming: false })
  if (!root) return null
  const md = block(root).replace(/\n{3,}/g, '\n\n').trim()
  return md || null
}

/** An answer's text with every `seshat-ui` block replaced by its Markdown; a block that cannot be read stays as written. */
export function copyableMarkdown(text: string): string {
  return text.replace(/```seshat-ui[^\n]*\n([\s\S]*?)(?:```|$)/g, (whole, code: string) => {
    const md = uiToMarkdown(code)
    return md === null ? whole : `\n${md}\n`
  })
}
