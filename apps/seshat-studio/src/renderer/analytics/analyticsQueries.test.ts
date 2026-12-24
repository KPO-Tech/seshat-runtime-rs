import { describe, expect, it } from 'vitest'
import type { ToolUseBlock } from '@renderer/api/types'
import { ANALYTICS_CHART_TOOL, ANALYTICS_QUERY_TOOL, analyticsQueries } from './AnalyticsResultView'

const call = (name: string, content: string | undefined, isError = false): ToolUseBlock =>
  ({ type: 'tool_use', id: `${name}-${content}`, name, input: {}, _result: content === undefined ? undefined : { content, isError } }) as unknown as ToolUseBlock

describe('analyticsQueries', () => {
  const ok = JSON.stringify({ result_id: 'r_1', project_id: 'abc' })

  it('keeps the queries of the analytics engine that returned a result, in order', () => {
    const first = call(ANALYTICS_QUERY_TOOL, ok)
    const second = call(ANALYTICS_QUERY_TOOL, JSON.stringify({ result_id: 'r_2', project_id: 'abc' }))
    expect(analyticsQueries([first, call('read_file', 'x'), second])).toEqual([first, second])
  })

  it('keeps a chart over a result too, as it is drawn like one', () => {
    const chart = call(ANALYTICS_CHART_TOOL, JSON.stringify({ result_id: 'r_3', project_id: 'abc' }))
    expect(analyticsQueries([chart])).toEqual([chart])
  })

  it('leaves out a query still running, one that failed, and one that did not name a result', () => {
    expect(analyticsQueries([call(ANALYTICS_QUERY_TOOL, undefined)])).toEqual([])
    expect(analyticsQueries([call(ANALYTICS_QUERY_TOOL, ok, true)])).toEqual([])
    expect(analyticsQueries([call(ANALYTICS_QUERY_TOOL, '{"error":"no"}')])).toEqual([])
    expect(analyticsQueries([call(ANALYTICS_QUERY_TOOL, 'not json')])).toEqual([])
  })

  it('leaves out the other tools of the engine', () => {
    expect(analyticsQueries([call('mcp__analytics__describe', ok)])).toEqual([])
  })
})
