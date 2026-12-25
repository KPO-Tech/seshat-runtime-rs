import { useMemo, useState, type ReactNode } from 'react'
import { Brain, Browser, ChartHistogram, Column, Down, Earth, FolderOpen, Robot, Terminal, Time, Tool } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { useStepDetail } from '@renderer/lib/stepDetail'
import { useUIStore } from '@renderer/stores/ui'
import { QuietToolGroup } from '../tools/QuietToolGroup'
import { toolStatus } from '../tools/quietGroupPhrase'
import { categoryIcon, toolCategory, toolLabel } from '../tools/toolDisplay'
import { familyOf, fitChips, isAgentControl, summarizeRun, type FamilyChip, type ToolFamily } from '../tools/families'
import type { ToolBlockProps } from '../tools/types'
import { stepLine, type StepLine } from './stepLine'
import type { FoldedToolItem } from './turns'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

type ToolItem = Extract<FoldedToolItem, { kind: 'tool' }>

/** The most family chips a header draws; the others are counted in a "+N" chip. */
const MAX_CHIPS = 4

const FAMILY_ICON: Record<ToolFamily, ReactNode> = {
  memory: <Brain size={12} />,
  web: <Earth size={12} />,
  browser: <Browser size={12} />,
  files: <FolderOpen size={12} />,
  commands: <Terminal size={12} />,
  board: <Column size={12} />,
  agents: <Robot size={12} />,
  analysis: <ChartHistogram size={12} />,
  other: <Tool size={12} />
}

const failedTool = (item: ToolItem) => toolStatus(item.tool) === 'failed'

type Segment = {
  key: string
  family: ToolFamily
  /** The calls and the thoughts between them: a thought never breaks a segment. */
  items: FoldedToolItem[]
}

/**
 * The run cut into segments by family, in the order they ran: consecutive calls of one family are one segment, and a thought belongs to
 * the segment it sits in (or the next one, at the start). The controls over an agent (wait, list, close) draw no line - their agent's
 * line says it all - unless one failed, which must not be lost.
 */
function segmentsOf(items: FoldedToolItem[]): Segment[] {
  const segments: Segment[] = []
  let pending: FoldedToolItem[] = []
  for (const item of items) {
    if (item.kind === 'thinking') {
      const last = segments[segments.length - 1]
      if (last) last.items.push(item)
      else pending.push(item)
      continue
    }
    if (isAgentControl(item.tool.name) && !failedTool(item)) continue
    const family = familyOf(item.tool.name)
    const last = segments[segments.length - 1]
    if (last && last.family === family) {
      last.items.push(item)
      continue
    }
    segments.push({ key: `${family}-${segments.length}`, family, items: [...pending, item] })
    pending = []
  }
  return segments
}

type Props = {
  items: FoldedToolItem[]
  sessionId?: string
  live?: boolean
  autoExpandTools?: boolean
  onSubmitPrompt?: ToolBlockProps['onSubmitPrompt']
}

/**
 * A run of consecutive steps (calls and thoughts, with no word of the agent between them): one line, folded while it works (the line
 * is the step at work) and after (the line says what it did, family by family), opened into one line per family and then into the calls
 * themselves. Nothing opens it but the reader's click, or their choice of the Detailed level; the click holds.
 */
export function ToolRunGroup({ items, sessionId, live = false, autoExpandTools = false, onSubmitPrompt }: Props) {
  const { t } = useTranslation('chat')
  const level = useStepDetail()
  const toolItems = useMemo(() => items.filter((item): item is ToolItem => item.kind === 'tool'), [items])
  const summary = useMemo(() => summarizeRun(items, failedTool), [items])
  const segments = useMemo(() => segmentsOf(items), [items])
  const runKey = `${sessionId ?? ''}:${toolItems[0]?.tool.id ?? ''}`
  const open = useUIStore((state) => state.runExpansion[runKey])
  const setRunExpansion = useUIStore((state) => state.setRunExpansion)
  const expanded = open ?? level === 'detailed'
  // One open level, never two: the run's header already says what a lone family did, and Detailed shows the calls themselves, so the
  // calls come straight under the header. Only a run of several families, at Standard or Compact, has a line per family to open.
  const flat = segments.length <= 1 || level === 'detailed'

  // A single call says nothing a summary could shorten.
  if (toolItems.length < 2) {
    return <QuietToolGroup items={items} sessionId={sessionId} live={live} autoExpandTools={autoExpandTools} onSubmitPrompt={onSubmitPrompt} />
  }

  const { shown, hidden } = fitChips(summary.chips, MAX_CHIPS)
  const toggle = () => setRunExpansion(runKey, !expanded)
  // Folded and still working: the line is the step at work. Opened, its steps are there to read, and it keeps the summary.
  const current = live && !expanded ? stepLine(items[items.length - 1]) : null

  return (
    <div className="flex flex-col">
      <div
        className="group inline-flex min-h-0 w-full cursor-pointer items-center gap-1.5 rounded px-1 py-1 text-left text-[11.5px] leading-snug text-app-text-muted transition-colors duration-150 hover:text-app-text"
        role="button"
        tabIndex={0}
        aria-expanded={expanded}
        aria-label={t(expanded ? 'chat.messages.toolRun.hide' : 'chat.messages.toolRun.show')}
        onClick={toggle}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault()
            toggle()
          }
        }}
      >
        {current ? (
          <StepAtWork line={current} steps={summary.steps} />
        ) : level === 'compact' ? (
          <span className="min-w-0 truncate">{chipsAsText(shown, hidden, t)}</span>
        ) : (
          <span className="flex min-w-0 flex-wrap items-center gap-1.5">
            {shown.map((chip) => (
              <Chip key={chip.family} chip={chip} label={familyLabel(chip.family, t)} />
            ))}
            {hidden.length > 0 && (
              <span className="rounded-full bg-[var(--surface-hover)] px-1.5 py-px text-[11px]" title={hidden.map((chip) => `${familyLabel(chip.family, t)} ${chip.count}`).join(', ')}>
                {t('chat.messages.toolRun.more', { count: hidden.length })}
              </span>
            )}
            {summary.thoughts > 0 && hidden.length === 0 && (
              <span className="inline-flex items-center gap-1 rounded-full bg-[var(--surface-hover)] px-1.5 py-px text-[11px] italic">
                <Time size={10} />
                {summary.thoughts}
              </span>
            )}
          </span>
        )}
        {summary.failed > 0 && (
          <span className="shrink-0 rounded-full bg-[rgba(var(--color-error-rgb),0.12)] px-1.5 py-px text-[11px] font-medium text-app-error">
            {t('chat.messages.toolRun.failed', { count: summary.failed })}
          </span>
        )}
        <span className={cx('ml-auto inline-flex shrink-0 items-center opacity-45 transition-transform duration-150', expanded && 'rotate-180')}>
          <Down size={10} />
        </span>
      </div>
      {expanded && (
        <div className="flex flex-col gap-1 pl-2">
          {flat ? (
            <QuietToolGroup items={segments.flatMap((segment) => segment.items)} sessionId={sessionId} live={live} autoExpandTools={autoExpandTools} onSubmitPrompt={onSubmitPrompt} />
          ) : (
            segments.map((segment, index) => (
              <SegmentRow
                key={segment.key}
                segment={segment}
                sessionId={sessionId}
                live={live && index === segments.length - 1}
                // While it runs, the segment at work is open; otherwise a line per family.
                openAtStart={live && index === segments.length - 1}
                autoExpandTools={autoExpandTools}
                onSubmitPrompt={onSubmitPrompt}
              />
            ))
          )}
        </div>
      )}
    </div>
  )
}

/** The step at work on the line of a folded run, with how many calls the run holds so far. */
function StepAtWork({ line, steps }: { line: StepLine; steps: number }) {
  const { t } = useTranslation('chat')
  return (
    <>
      <span className="inline-flex size-3.5 shrink-0 items-center justify-center">
        {line.kind === 'thinking' ? (
          <Time size={11} />
        ) : line.running ? (
          <span className="size-2.5 animate-spin rounded-full border-[1.5px] border-[rgba(239,124,47,0.2)] border-t-[var(--accent-primary)]" />
        ) : (
          categoryIcon(line.name)
        )}
      </span>
      {/* A thought reads as it does on a line of its own (QuietToolGroup); a call has its name set apart from what it is on. */}
      <span className={cx('shrink-0', line.kind === 'thinking' ? 'italic' : 'font-medium text-app-text-secondary')}>
        {line.kind === 'thinking' ? t('chat.tools.quietToolGroup.thinking') : line.label}
      </span>
      <span className={cx('min-w-0 flex-1 truncate', line.kind === 'thinking' && 'italic opacity-70')}>
        {line.kind === 'thinking' && line.detail ? `· ${line.detail}` : line.detail}
      </span>
      <span className="shrink-0 tabular-nums">{t('chat.messages.toolRun.steps', { count: steps })}</span>
    </>
  )
}

function Chip({ chip, label }: { chip: FamilyChip; label: string }) {
  return (
    <span className="inline-flex items-center gap-1 rounded-full bg-[var(--surface-hover)] px-1.5 py-px text-[11px] text-app-text-secondary">
      <span className="inline-flex shrink-0 items-center text-app-text-muted">{FAMILY_ICON[chip.family]}</span>
      {label}
      <span className="tabular-nums">{chip.count}</span>
    </span>
  )
}

function chipsAsText(shown: FamilyChip[], hidden: FamilyChip[], t: (key: string, options?: Record<string, unknown>) => string): string {
  const parts = shown.map((chip) => `${chip.count} ${familyLabel(chip.family, t).toLowerCase()}`)
  if (hidden.length > 0) parts.push(t('chat.messages.toolRun.more', { count: hidden.length }))
  return parts.join(' · ')
}

// Each key is written out, because a key built from a variable cannot be checked against the catalogues (see scripts/i18n-scan.mjs).
function familyLabel(family: ToolFamily, t: (key: string, options?: Record<string, unknown>) => string): string {
  switch (family) {
    case 'memory':
      return t('chat.messages.toolRun.family.memory')
    case 'web':
      return t('chat.messages.toolRun.family.web')
    case 'browser':
      return t('chat.messages.toolRun.family.browser')
    case 'files':
      return t('chat.messages.toolRun.family.files')
    case 'commands':
      return t('chat.messages.toolRun.family.commands')
    case 'board':
      return t('chat.messages.toolRun.family.board')
    case 'agents':
      return t('chat.messages.toolRun.family.agents')
    case 'analysis':
      return t('chat.messages.toolRun.family.analysis')
    default:
      return t('chat.messages.toolRun.family.other')
  }
}

/** The line of a segment: its family and what was done in it, in a few words. */
function segmentPhrase(segment: Segment, t: (key: string, options?: Record<string, unknown>) => string): string {
  const tools = segment.items.filter((item): item is ToolItem => item.kind === 'tool' && !isAgentControl(item.tool.name))
  const count = tools.length
  const label = familyLabel(segment.family, t)
  const failures = segment.items.filter((item): item is ToolItem => item.kind === 'tool' && failedTool(item)).length
  const failedPart = failures > 0 ? ` · ${t('chat.messages.toolRun.failed', { count: failures })}` : ''
  switch (segment.family) {
    case 'web': {
      const searches = tools.filter((item) => item.tool.name === 'web_search').length
      const pages = count - searches
      const parts = [
        searches > 0 ? t('chat.messages.toolRun.seg.search', { count: searches }) : '',
        pages > 0 ? t('chat.messages.toolRun.seg.page', { count: pages }) : ''
      ].filter(Boolean)
      return `${label} · ${parts.join(', ')}${failedPart}`
    }
    case 'files': {
      const by = (category: string) => tools.filter((item) => toolCategory(item.tool.name) === category).length
      const parts = [
        by('read') > 0 ? t('chat.messages.toolRun.seg.read', { count: by('read') }) : '',
        by('edit') > 0 ? t('chat.messages.toolRun.seg.edit', { count: by('edit') }) : '',
        by('write') > 0 ? t('chat.messages.toolRun.seg.write', { count: by('write') }) : '',
        by('search') > 0 ? t('chat.messages.toolRun.seg.find', { count: by('search') }) : ''
      ].filter(Boolean)
      return parts.length > 0 ? `${label} · ${parts.join(', ')}${failedPart}` : `${label} · ${count}${failedPart}`
    }
    case 'board': {
      // What the board was done to, counting the calls that did it.
      const done = (...names: string[]) => tools.filter((item) => names.includes(item.tool.name) && !failedTool(item)).length
      const [read, add, update, move] = [done('board_read'), done('board_add_card', 'board_add_milestone'), done('board_update_card', 'board_update_milestone'), done('board_move_card')]
      const parts = [
        read > 0 ? t('chat.messages.toolRun.seg.boardRead', { count: read }) : '',
        add > 0 ? t('chat.messages.toolRun.seg.boardAdd', { count: add }) : '',
        update > 0 ? t('chat.messages.toolRun.seg.boardUpdate', { count: update }) : '',
        move > 0 ? t('chat.messages.toolRun.seg.boardMove', { count: move }) : ''
      ].filter(Boolean)
      return parts.length > 0 ? `${label} · ${parts.join(', ')}${failedPart}` : `${label} · ${count}${failedPart}`
    }
    case 'other':
      return `${tools[0] ? toolLabel(tools[0].tool.name) : label} · ${count}${failedPart}`
    default:
      return `${label} · ${count}${failedPart}`
  }
}

function SegmentRow({
  segment,
  sessionId,
  live,
  openAtStart,
  autoExpandTools,
  onSubmitPrompt
}: Omit<Props, 'items'> & { segment: Segment; openAtStart: boolean }) {
  const { t } = useTranslation('chat')
  const [open, setOpen] = useState<boolean | null>(null)
  const expanded = open ?? openAtStart
  const calls = segment.items.filter((item): item is ToolItem => item.kind === 'tool')
  const failures = calls.filter(failedTool).length
  const body = (
    <QuietToolGroup items={segment.items} sessionId={sessionId} live={live} autoExpandTools={autoExpandTools} onSubmitPrompt={onSubmitPrompt} />
  )

  // A segment of one call (an agent is one, whatever its waits) is that line: a header over it would be the same thing twice.
  if (calls.length < 2) return <div className="pl-1">{body}</div>

  return (
    <div className="flex flex-col">
      <div
        className="inline-flex min-h-0 w-full cursor-pointer items-center gap-1.5 rounded px-1 py-0.5 text-left text-[11.5px] leading-snug text-app-text-muted transition-colors duration-150 hover:text-app-text"
        role="button"
        tabIndex={0}
        aria-expanded={expanded}
        onClick={() => setOpen(!expanded)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault()
            setOpen(!expanded)
          }
        }}
      >
        <span className={cx('inline-flex size-3.5 shrink-0 items-center justify-center', failures > 0 ? 'text-app-error' : 'text-app-text-muted')}>{FAMILY_ICON[segment.family]}</span>
        <span className={cx('min-w-0 truncate', failures > 0 && 'text-app-error')}>{segmentPhrase(segment, t)}</span>
        <span className={cx('ml-auto inline-flex shrink-0 items-center opacity-45 transition-transform duration-150', expanded && 'rotate-180')}>
          <Down size={10} />
        </span>
      </div>
      {expanded && <div className="pl-2">{body}</div>}
    </div>
  )
}
