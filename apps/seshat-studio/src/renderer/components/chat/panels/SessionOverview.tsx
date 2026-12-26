import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { CheckOne, Down } from '@icon-park/react'
import { useContextUsage } from '@renderer/hooks/useContextUsage'
import { currentSandbox } from '@renderer/components/config/environment/sandboxApi'
import { confinementView } from '@renderer/components/config/environment/confinementView'
import { fetchMCPServers } from '@renderer/components/config/mcp/mcpApi'
import type { MCPServer } from '@renderer/components/config/mcp/mcpTypes'
import { FileIcon } from '@renderer/components/ui/FileIcon'
import { collectChangedFiles, mostWantedFirst } from '@renderer/lib/changedFiles'
import { useOutputsCard } from '@renderer/stores/outputsCard'
import { collectPullCandidates, mergeRequestMessage, type PullRequest } from '@renderer/lib/pullRequests'
import { useChat } from '@renderer/hooks/useChat'
import { useArmedPulls, usePullMergeStore } from '@renderer/stores/pullMerge'
import { gitFolder } from '@renderer/lib/gitFolder'
import { useGitState } from '@renderer/hooks/useGitState'
import { ChangesList } from './changes/ChangesList'
import { usePullRequests } from './changes/usePullRequests'
import { api, ApiError } from '@renderer/api/client'
import { derivePlanSnapshot, type PlanItem } from '@renderer/lib/plan'
import { compactionNote, connectorRows, environmentRows, formatTokens, liveContextAfterCompaction, type CompactionOutcome } from '@renderer/lib/sessionOverview'
import { formatDuration } from '@renderer/lib/turnTiming'
import { useSessionStore } from '@renderer/stores/session'
import { useCondenseTurns } from '@renderer/lib/condenseTurns'
import { useUIStore } from '@renderer/stores/ui'
import { useTranslation } from 'react-i18next'
import { useStreamingTools } from '@renderer/components/chat/state/useStreamingTools'
import { FileStatusMark } from '@renderer/components/chat/messages/FileStatusMark'

// The files the Results card shows before being asked for all of them: enough to see what was made, short enough not to scroll.
const OUTPUTS_SHOWN = 7

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

const EMPTY: never[] = []

// 'panel' is the cards of the session panel; 'ask' draws the same cards the way the Ask view draws the ones on its right (see AskSidebar).
export type OverviewVariant = 'panel' | 'ask'
const VariantContext = createContext<OverviewVariant>('panel')

type Props = {
  sessionId: string
  webCount: number
  toolCount: number
  // The links to the lists behind the Activity card; a surface without those lists leaves them out.
  onOpenWeb?: () => void
  onOpenTools?: () => void
  variant?: OverviewVariant
}

/**
 * The home of the session panel: a few cards, each answering one question (where do commands run, how full is the
 * context, what is connected, which files came out, how much happened). A card with nothing to show is not drawn.
 */
export function SessionOverview({ sessionId, webCount, toolCount, onOpenWeb, onOpenTools, variant = 'panel' }: Props) {
  const { t } = useTranslation('chat')
  const agentState = useSessionStore((s) => s.getAgentState(sessionId))
  const session = useSessionStore((s) => s.sessions.find((item) => item.id === sessionId))
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const outputsOpen = useOutputsCard((s) => s.open)
  const setOutputsOpen = useOutputsCard((s) => s.setOpen)
  const [everyOutput, setEveryOutput] = useState(false)
  const condenseTurns = useCondenseTurns(session?.projectPath)
  const setCondenseChoice = useUIStore((s) => s.setCondenseChoice)
  const messages = session?.messages ?? EMPTY
  const streaming = useStreamingTools(sessionId)
  const plan = useMemo(() => derivePlanSnapshot(messages, streaming), [messages, streaming])

  const [confinement, setConfinement] = useState<{ label: string; confined: boolean } | null>(null)
  const [servers, setServers] = useState<MCPServer[]>([])
  const [compacting, setCompacting] = useState(false)
  const [compactNote, setCompactNote] = useState<{ text: string; failed: boolean } | null>(null)

  useEffect(() => {
    let cancelled = false
    void currentSandbox()
      .then(({ mode, directConfined }) => {
        if (cancelled) return
        const view = confinementView(mode, directConfined, t)
        setConfinement({ label: view.label, confined: view.confined })
      })
      .catch(() => undefined)
    void fetchMCPServers().then((list) => { if (!cancelled) setServers(list) }).catch(() => undefined)
    return () => { cancelled = true }
  }, [])

  const { usage: context, windowTokens } = useContextUsage(sessionId)
  const folder = gitFolder(session)
  const pullCandidates = useMemo(() => collectPullCandidates(messages), [messages])
  const { result: pullResult, refresh: refreshPulls } = usePullRequests(pullCandidates)
  const { sendMessage } = useChat(sessionId)
  const armed = useArmedPulls(sessionId)
  const [mergeNote, setMergeNote] = useState<string | null>(null)

  // The merge is asked of the agent, in the conversation, so it runs under the agent's permissions and shows in the chat. A running turn
  // would drop the message (sendMessage does nothing then): the person is told to wait instead.
  function askToMerge(pull: PullRequest) {
    if (useSessionStore.getState().isSessionStreaming(sessionId)) {
      setMergeNote('The agent is still working. Ask again when its turn ends, or choose "Merge when ready".')
      return
    }
    setMergeNote(null)
    void sendMessage(mergeRequestMessage(pull))
  }

  function toggleArmed(pull: PullRequest) {
    const store = usePullMergeStore.getState()
    if (armed.includes(pull.url)) store.disarm(sessionId, pull.url)
    else store.arm(sessionId, pull.url)
  }

  // Compacts the conversation now instead of waiting for the automatic threshold. Not while a turn is running: a
  // compaction rewrites the conversation that turn is using (the server refuses it too).
  async function compactNow() {
    if (compacting) return
    setCompacting(true)
    setCompactNote(null)
    try {
      const outcome = await api.post<CompactionOutcome>(`/sessions/${sessionId}/compact`)
      const live = liveContextAfterCompaction(outcome, agentState.liveContext, windowTokens)
      useSessionStore.getState().updateAgentState(sessionId, { liveContext: live })
      setCompactNote({ text: compactionNote(outcome), failed: false })
    } catch (error) {
      const text = error instanceof ApiError || error instanceof Error ? error.message : 'Compaction failed.'
      setCompactNote({ text, failed: true })
    } finally {
      setCompacting(false)
    }
  }

  const git = useGitState(folder)
  const environment = environmentRows({ folder, git, confinement }, t)
  const connectors = connectorRows(servers)
  const outputs = useMemo(() => mostWantedFirst(collectChangedFiles(messages)), [messages])
  const hasActivity = agentState.turnNumber > 0 || toolCount > 0 || webCount > 0

  const cards: ReactNode[] = []

  if (environment.length > 0) {
    cards.push(
      <OverviewCard key="environment" title={t('chat.panels.sessionOverview.environment')}>
        <dl className="m-0 grid grid-cols-[minmax(0,1fr)] gap-1.5">
          {environment.map((row) => (
            <div key={row.label} className="grid grid-cols-[72px_minmax(0,1fr)] items-baseline gap-2">
              <dt className="text-[11px] text-[var(--text-muted)]">{row.label}</dt>
              <dd className={cx('m-0 truncate text-[12px]', row.tone === 'warn' ? 'font-semibold text-[var(--accent-warning)]' : 'text-[var(--text-primary)]')} title={row.title ?? row.value}>
                {row.value}
              </dd>
            </div>
          ))}
        </dl>
      </OverviewCard>
    )
  }

  if (context) {
    const high = (context.percent ?? 0) >= 85
    cards.push(
      <OverviewCard key="context" title={t('chat.panels.sessionOverview.context')}>
        <div className="flex items-baseline justify-between gap-2">
          <span className="text-[13px] font-semibold text-[var(--text-primary)]">{context.percent !== null ? t('chat.panels.sessionOverview.percentUsed', { percent: context.percent }) : t('chat.panels.sessionOverview.tokensUsed', { value: formatTokens(context.used) })}</span>
          {context.window !== null && (
            <span className="text-[11px] tabular-nums text-[var(--text-muted)]">{formatTokens(context.used)} / {formatTokens(context.window)}</span>
          )}
        </div>
        {context.percent !== null && (
          <div className="relative mt-2 h-1.5 overflow-hidden rounded-full bg-[var(--surface-muted)]">
            <div
              className={cx('h-full rounded-full transition-[width] duration-300', high ? 'bg-[var(--accent-warning)]' : 'bg-[var(--accent-primary)]')}
              style={{ width: `${context.percent}%` }}
            />
            {context.compactAtPercent !== null && (
              <span
                className="absolute inset-y-0 w-px bg-[var(--text-muted)] opacity-70"
                style={{ left: `${context.compactAtPercent}%` }}
                title={t('chat.panels.sessionOverview.compactsAt', { percent: context.compactAtPercent })}
              />
            )}
          </div>
        )}
        <div className="mt-2 grid grid-cols-2 gap-x-3 text-[11px] text-[var(--text-muted)]">
          <span>{t('chat.panels.sessionOverview.sent')} <b className="font-semibold tabular-nums text-[var(--text-secondary)]">{formatTokens(agentState.inputTokens)}</b></span>
          <span>{t('chat.panels.sessionOverview.replied')} <b className="font-semibold tabular-nums text-[var(--text-secondary)]">{formatTokens(agentState.outputTokens)}</b></span>
        </div>
        <div className="mt-2 flex items-center gap-2">
          <button
            type="button"
            className="cursor-pointer rounded border border-[var(--border-soft)] bg-transparent px-2 py-0.5 text-[11px] text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-50"
            disabled={compacting || agentState.isThinking}
            onClick={() => { void compactNow() }}
            title={t('chat.panels.sessionOverview.summarizeTheOlderPartOf')}
          >
            {compacting ? t('chat.panels.sessionOverview.compacting') : t('chat.panels.sessionOverview.compactNow')}
          </button>
          <button
            type="button"
            role="checkbox"
            aria-checked={condenseTurns}
            title={t('chat.panels.sessionOverview.condenseTurnsHint')}
            onClick={() => setCondenseChoice(!condenseTurns)}
            className="ml-auto flex shrink-0 cursor-pointer items-center gap-1.5 border-0 bg-transparent p-0 text-[11px] text-[var(--text-muted)] hover:text-[var(--text-secondary)]"
          >
            <span
              className={cx(
                'flex size-[13px] shrink-0 items-center justify-center rounded-[3px] border transition-colors',
                condenseTurns
                  ? 'border-[var(--accent-primary)] bg-[var(--accent-primary)] text-app-on-primary'
                  : 'border-[var(--border-strong)] bg-transparent',
              )}
            >
              {condenseTurns && <CheckOne size={9} />}
            </span>
            {t('chat.panels.sessionOverview.condenseTurns')}
          </button>
          {compactNote && (
            <span className={cx('min-w-0 flex-1 text-[11px]', compactNote.failed ? 'text-[var(--accent-warning)]' : 'text-[var(--text-muted)]')} role="status">
              {compactNote.text}
            </span>
          )}
        </div>
      </OverviewCard>
    )
  }

  if (pullResult && pullResult.pulls.length > 0) {
    cards.push(
      <OverviewCard key="changes" title={t('chat.panels.sessionOverview.changes')}>
        <ChangesList
          pulls={pullResult.pulls}
          onRefresh={() => { void refreshPulls() }}
          {...(variant === 'panel' ? { onMerge: askToMerge, armed, onToggleArmed: toggleArmed } : {})}
        />
        {pullResult.note && <div className="mt-1.5 text-[11px] text-[var(--text-muted)]">{pullResult.note}</div>}
        {mergeNote && <div className="mt-1.5 text-[11px] text-[var(--text-muted)]">{mergeNote}</div>}
      </OverviewCard>
    )
  }

  if (connectors.total > 0) {
    cards.push(
      <OverviewCard key="connectors" title={t('chat.panels.sessionOverview.connectors')} count={connectors.total} defaultOpen={false}>
        <ul className="m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-1.5 p-0">
          {connectors.shown.map((row) => (
            <li key={row.id} className="flex items-center gap-2 text-[12px] text-[var(--text-primary)]">
              <span className="flex size-5 shrink-0 items-center justify-center rounded bg-[var(--surface-muted)] text-[10px] font-bold uppercase text-[var(--text-secondary)]">{row.name.slice(0, 1)}</span>
              <span className="min-w-0 flex-1 truncate">{row.name}</span>
              {row.kind && <span className="shrink-0 text-[10px] uppercase text-[var(--text-muted)]">{row.kind}</span>}
            </li>
          ))}
        </ul>
        {connectors.hidden > 0 && <div className="mt-1.5 text-[11px] text-[var(--text-muted)]">{t('chat.panels.sessionOverview.andMore', { total: connectors.hidden })}</div>}
      </OverviewCard>
    )
  }

  if (outputs.length > 0) {
    cards.push(
      <OverviewCard key="outputs" title={t('chat.panels.sessionOverview.outputs')} count={outputs.length} opened={outputsOpen} onOpenChange={(next) => { setOutputsOpen(next); if (!next) setEveryOutput(false) }}>
        <ul className="m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-0.5 p-0">
          {(everyOutput || outputs.length <= OUTPUTS_SHOWN + 1 ? outputs : outputs.slice(0, OUTPUTS_SHOWN)).map((file) => (
            <li key={file.path}>
              <button
                type="button"
                title={file.path}
                onClick={() => openRightPanel({ kind: 'files', title: t('chat.panels.sessionOverview.files'), sessionId, focusPath: file.path })}
                className="flex w-full cursor-pointer items-center gap-2 rounded-md border-0 bg-transparent px-1 py-1 text-left hover:bg-[var(--surface-hover)]"
              >
                <FileIcon path={file.path} size={16} className="shrink-0" />
                <span className="min-w-0 flex-1 truncate text-[12px] text-[var(--text-primary)]">{file.name}</span>
                <FileStatusMark status={file.status} />
              </button>
            </li>
          ))}
        </ul>
        {!everyOutput && outputs.length > OUTPUTS_SHOWN + 1 && (
          <button type="button" onClick={() => setEveryOutput(true)} className="mt-1 w-full cursor-pointer rounded-md border-0 bg-transparent px-1 py-1 text-left text-[11.5px] text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]">
            {t('chat.messages.changedFiles.more', { count: outputs.length - OUTPUTS_SHOWN })}
          </button>
        )}
      </OverviewCard>
    )
  }

  if (hasActivity) {
    cards.push(
      <OverviewCard key="activity" title={t('chat.panels.sessionOverview.activity')}>
        <div className="grid grid-cols-3 gap-2 text-center">
          <Figure label={t('chat.panels.sessionOverview.turns')} value={agentState.turnNumber > 0 ? String(agentState.turnNumber) : '-'} />
          <Figure label={t('chat.panels.sessionOverview.tools')} value={String(toolCount)} />
          <Figure label={t('chat.panels.sessionOverview.sites')} value={String(webCount)} />
        </div>
        {agentState.lastTurnTiming && (
          <div className="mt-2 grid grid-cols-2 gap-x-3 text-[11px] text-[var(--text-muted)]">
            <span title={t('chat.panels.sessionOverview.fromSendingToTheFirst')}>{t('chat.panels.sessionOverview.firstToken')} <b className="font-semibold tabular-nums text-[var(--text-secondary)]">{agentState.lastTurnTiming.ttftMs === null ? '-' : formatDuration(agentState.lastTurnTiming.ttftMs)}</b></span>
            <span>{t('chat.panels.sessionOverview.lastTurn')} <b className="font-semibold tabular-nums text-[var(--text-secondary)]">{formatDuration(agentState.lastTurnTiming.durationMs)}</b></span>
          </div>
        )}
        {((toolCount > 0 && onOpenTools) || (webCount > 0 && onOpenWeb)) && (
          <div className="mt-2 flex flex-wrap gap-1.5">
            {toolCount > 0 && onOpenTools && <PageLink onClick={onOpenTools}>{t('chat.panels.sessionOverview.allTools')}</PageLink>}
            {webCount > 0 && onOpenWeb && <PageLink onClick={onOpenWeb}>{t('chat.panels.sessionOverview.sitesVisited')}</PageLink>}
          </div>
        )}
      </OverviewCard>
    )
  }

  if (plan.items.length > 0) {
    cards.push(
      <PlanCard
        key="plan"
        items={plan.items}
        completedCount={plan.completedCount}
        artifact={session?.planArtifact}
        sessionId={sessionId}
      />,
    )
  }

  if (cards.length === 0) {
    return <p className="m-0 p-1 text-[12px] italic text-[var(--text-muted)]">{t('chat.panels.sessionOverview.nothingToShowYetThis')}</p>
  }
  return (
    <VariantContext.Provider value={variant}>
      <div className="flex flex-col gap-3">{cards}</div>
    </VariantContext.Provider>
  )
}

function OverviewCard({
  title,
  count,
  summary,
  defaultOpen = true,
  opened,
  onOpenChange,
  children,
}: {
  title: string
  count?: number
  /** What the card shows without being opened, beside its title. */
  summary?: ReactNode
  defaultOpen?: boolean
  /** Kept by the caller, who is told when the person opens or closes the card. */
  opened?: boolean
  onOpenChange?: (open: boolean) => void
  children: ReactNode
}) {
  const [own, setOwn] = useState(defaultOpen)
  const open = opened ?? own
  const ask = useContext(VariantContext) === 'ask'
  return (
    // min-w-0: a card is as wide as its column, whatever its content (a long line wraps or is cut inside it).
    <section className={ask ? 'min-w-0 rounded-[16px] border border-app-border-subtle bg-[color-mix(in_srgb,var(--surface-panel)_92%,var(--surface-root))]' : 'min-w-0 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]'}>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => (onOpenChange ?? setOwn)(!open)}
        className={cx('flex w-full cursor-pointer items-center justify-between gap-2 border-0 bg-transparent text-left', ask ? 'rounded-[16px] px-4 py-3' : 'rounded-xl px-3.5 py-2.5')}
      >
        {/* A section title as in the calm layout: small capitals, letter-spaced, a mark before it. */}
        <span className={cx('border-l-2 border-[var(--accent-mark)] pl-2 font-semibold uppercase tracking-[0.09em] text-[var(--text-secondary)]', ask ? 'text-[11px]' : 'text-[10.5px]')}>{title}</span>
        <span className="flex items-center gap-2 text-[var(--text-muted)]">
          {summary}
          {count !== undefined && <span className="text-[11px] tabular-nums">{count}</span>}
          <Down size={11} className={cx('transition-transform duration-150', !open && '-rotate-90')} />
        </span>
      </button>
      {open && <div className={ask ? 'px-4 pb-3.5' : 'px-3.5 pb-3'}>{children}</div>}
    </section>
  )
}

function PlanCard({
  items,
  completedCount,
  artifact,
  sessionId,
}: {
  items: PlanItem[]
  completedCount: number
  artifact?: string
  sessionId: string
}) {
  const { t } = useTranslation('chat')
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const percent = Math.round((completedCount / items.length) * 100)

  return (
    <OverviewCard
      title={t('chat.panels.computerPanel.plan')}
      defaultOpen={false}
      summary={
        <>
          <span className="h-1 w-14 overflow-hidden rounded-full bg-[var(--surface-muted)]">
            <span className="block h-full rounded-full bg-[var(--accent-primary)]" style={{ width: `${percent}%` }} />
          </span>
          <span className="text-[11px] tabular-nums">
            {completedCount}/{items.length}
          </span>
        </>
      }
    >
      {/* One column no wider than the card: a step's text wraps inside it, whole, instead of running past its edge. */}
      <ul className="m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-1.5 p-0">
        {items.map((item) => (
          <li key={item.id} className="flex items-start gap-2">
            {item.status === 'completed' ? (
              <span className="mt-0.5 flex size-[13px] shrink-0 items-center justify-center rounded-full bg-app-success text-app-bg">
                <CheckOne size={8} />
              </span>
            ) : (
              <span
                className={cx(
                  'mt-1.5 size-[7px] shrink-0 rounded-full',
                  item.status === 'in_progress'
                    ? 'bg-[var(--accent-primary)]'
                    : item.status === 'failed'
                      ? 'bg-app-error'
                      : 'bg-[var(--text-muted)]',
                )}
              />
            )}
            <span
              className={cx(
                'min-w-0 flex-1 text-[12px] leading-snug [overflow-wrap:anywhere]',
                item.status === 'completed' ? 'text-[var(--text-muted)]' : 'text-[var(--text-primary)]',
              )}
              title={item.title || t('chat.panels.computerPanel.unnamedTask')}
            >
              {item.title || t('chat.panels.computerPanel.unnamedTask')}
            </span>
          </li>
        ))}
      </ul>
      {artifact && (
        <button
          type="button"
          className="mt-2 cursor-pointer border-0 bg-transparent p-0 text-[11px] font-semibold text-[var(--accent-text)] hover:underline"
          onClick={() =>
            openRightPanel({
              kind: 'markdown',
              title: t('chat.panels.computerPanel.implementationPlan'),
              sessionId,
              markdown: artifact,
            })
          }
        >
          {t('chat.panels.computerPanel.viewFullPlan')}
        </button>
      )}
    </OverviewCard>
  )
}

function Figure({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-lg bg-[var(--surface-muted)] px-2 py-1.5">
      <div className="font-mono text-[15px] font-bold tabular-nums text-[var(--text-primary)]">{value}</div>
      <div className="text-[10px] uppercase tracking-wide text-[var(--text-muted)]">{label}</div>
    </div>
  )
}

function PageLink({ onClick, children }: { onClick: () => void; children: string }) {
  return (
    <button type="button" onClick={onClick} className="cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2 py-1 text-[11px] font-semibold text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]">
      {children}
    </button>
  )
}
