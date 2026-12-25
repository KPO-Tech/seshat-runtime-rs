// Analytics (phase 32): what the person sees of a query the analytics engine ran. The model was told the result's shape and
import './analytics.css'
// nothing of its cells; the full result is read here from the host, behind the token, and drawn as a table and a chart.
import { useMemo, useState } from 'react'
import { FullScreenOne, Pin } from '@icon-park/react'
import { Menu } from '@renderer/components/ui/Dropdown'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { useUIStore } from '@renderer/stores/ui'
import { RichBlock } from '@renderer/components/chat/richblocks/view/RichBlock'
import type { ToolUseBlock } from '@renderer/api/types'
import type { ToolViewProps } from '@renderer/components/chat/tools/types'
import { i18n } from '@renderer/i18n'
import { rowsPhrase } from './stepLabel'
import { rememberProject } from './resolver'
import { chartProgram } from './resultToDsl'
import { Code } from '@renderer/components/ui/Code'
import { ResultTable } from './ResultTable'
import { CELL_ROWS, isNumber } from './tableChunks'
import { onDashboardPage, dashboardChanged, pinResult, readBoard } from './dashboardApi'
import { pinKind } from './dashboardLayout'
import { useStoredResult } from './useStoredResult'

type Told = { result_id?: string; project_id?: string }

export const ANALYTICS_QUERY_TOOL = 'mcp__analytics__query'
export const ANALYTICS_CHART_TOOL = 'mcp__analytics__chart'

/** The tools whose answer is a stored result the page draws: a query, and a chart over one. */
export const isResultTool = (name: string): boolean => name === ANALYTICS_QUERY_TOOL || name === ANALYTICS_CHART_TOOL

function told(content: string | undefined): Told {
  try {
    return JSON.parse(content ?? '{}') as Told
  } catch {
    return {}
  }
}

/** The analytics queries of a list of tool calls whose result is in and not an error, in order: the ones the answer shows. */
export function analyticsQueries(tools: ToolUseBlock[]): ToolUseBlock[] {
  const queries = tools.filter((tool) => isResultTool(tool.name) && tool._result && !tool._result.isError && told(tool._result.content).result_id)
  // The references of the rich blocks that follow are about the results of this project (see resolver.ts).
  queries.forEach((tool) => rememberProject(told(tool._result?.content).project_id))
  return queries
}

/** What the step of the query says in the folded steps: the result itself is drawn in the answer, once. */
export function AnalyticsResultNote({ result }: ToolViewProps) {
  const { result_id: id } = told(result?.content)
  if (!id) return null
  return <div className="text-[11px] text-app-text-muted">{i18n.t('chat:chat.analytics.resultNote', { id })}</div>
}

/**
 * The result of a query, drawn in the answer as a notebook cell, edge to edge of the conversation: the query in a code cell, a small gap, then
 * its result, a chart and the first rows of a table with no frame, so a wide table scrolls sideways and its edges are the page's. A click
 * on the table (anywhere) opens the whole result in the side panel (phase 33, 33.3b).
 */
export function AnalyticsResultView({ result, sessionId }: Pick<ToolViewProps, 'result'> & { sessionId?: string }) {
  const { result_id: id, project_id: project } = useMemo(() => told(result?.content), [result?.content])
  const { data, error } = useStoredResult(project, id)
  const openRightPanel = useUIStore((state) => state.openRightPanel)

  const [pinFailed, setPinFailed] = useState('')
  const [choices, setChoices] = useState<{ board: string; title: string }[] | null>(null)

  if (!id || !project) return null
  if (error) return <div className="text-xs text-app-text-muted">{i18n.t('chat:chat.analytics.resultUnavailable', { message: error })}</div>
  if (!data) return <div className="text-xs text-app-text-muted">…</div>
  const chart = chartProgram(data)
  const total = data.rows.length
  const open = () => openRightPanel({ kind: 'analysisTable', title: data.title || data.id, analyticsProject: project, analyticsResult: id })
  const pinTo = (board?: string) => {
    setPinFailed('')
    pinResult(project, id, pinKind(data, chart !== null, isNumber), data.title || data.id, board)
      .then((pinned) => {
        if (!onDashboardPage()) openRightPanel({ kind: 'analysisDashboard', title: i18n.t('chat:chat.analytics.dashboardName'), analyticsProject: project, sessionId })
        dashboardChanged(pinned.board)
      })
      .catch((failure) => setPinFailed(String(failure?.message ?? failure)))
  }
  // With several dashboards in the project, the person says which one.
  const pin = () => {
    setPinFailed('')
    readBoard(project)
      .then((current) => ((current.boards?.length ?? 0) > 1 ? setChoices(current.boards ?? []) : pinTo()))
      .catch((failure) => setPinFailed(String(failure?.message ?? failure)))
  }
  return (
    <div className="analytics-bleed w-full">
      <div className="flex items-center gap-2 px-4 py-1.5">
        <span className="min-w-0 flex-1 truncate text-[12px] font-semibold">{data.title || data.id}</span>
        <span className="shrink-0 text-[11px] text-app-text-muted">
          {rowsPhrase(total)} · {i18n.t('chat:chat.analytics.computedHere')} · <code>{data.id}</code>
        </span>
        <div className="relative shrink-0">
          <Tooltip label={i18n.t('chat:chat.analytics.pin')}>
            <button type="button" onClick={pin} aria-label={i18n.t('chat:chat.analytics.pin')} className="flex size-6 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text">
              <Pin size={14} />
            </button>
          </Tooltip>
          {choices && (
            <Menu
              label={i18n.t('chat:chat.analytics.dashboardChoose')}
              onClose={() => setChoices(null)}
              items={[
                ...choices.map((other) => ({ id: other.board, label: other.title || i18n.t('chat:chat.analytics.dashboardUntitled', { board: other.board.slice(1) }), onSelect: () => pinTo(other.board) })),
                { id: 'new', label: i18n.t('chat:chat.analytics.dashboardNew'), onSelect: () => pinTo('new') }
              ]}
            />
          )}
        </div>
        <Tooltip label={i18n.t('chat:chat.analytics.openTable')}>
          <button type="button" onClick={open} aria-label={i18n.t('chat:chat.analytics.openTable')} className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text">
            <FullScreenOne size={14} />
          </button>
        </Tooltip>
      </div>
      {pinFailed && <div className="px-4 pb-1 text-[11px] text-app-text-muted">{pinFailed}</div>}
      {data.sql ? (
        <div className="overflow-x-auto bg-[var(--color-code-bg)] px-4 py-3 font-mono text-[12px] leading-relaxed text-[var(--color-code-fg)]">
          <div className="mb-1 font-sans text-[10px] font-semibold uppercase tracking-wide text-app-text-muted">{i18n.t('chat:chat.analytics.sqlCell')}</div>
          <div className="w-max min-w-full whitespace-pre">
            <Code code={data.sql} language="sql" inline />
          </div>
        </div>
      ) : null}
      <div className="h-2" />
      {chart && (
        <div className="px-4 pb-2">
          <RichBlock code={`root = Stack([${chart}])`} streaming={false} fallback={<pre className="text-xs">{chart}</pre>} />
        </div>
      )}
      <div role="button" tabIndex={0} onClick={open} onKeyDown={(event) => event.key === 'Enter' && open()} title={i18n.t('chat:chat.analytics.openTable')} className="cursor-pointer overflow-x-auto border-y border-app-border-subtle bg-app-surface">
        <ResultTable data={data} rows={CELL_ROWS} />
        {total > CELL_ROWS && <div className="px-3 py-1.5 text-[11px] text-app-text-muted">{i18n.t('chat:chat.analytics.moreRows', { count: total - CELL_ROWS })}</div>}
      </div>
    </div>
  )
}
