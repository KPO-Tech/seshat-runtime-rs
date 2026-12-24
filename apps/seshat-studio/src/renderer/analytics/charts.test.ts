import { describe, expect, it } from 'vitest'
import { parseUi } from '@renderer/components/chat/richblocks/lang/parseUi'
import { DRAWN_COMPONENTS } from '@renderer/components/chat/richblocks/view/registry'
import { substitute } from './dataRefs'
import type { StoredResult } from './resultToDsl'

const result: StoredResult = {
  id: 'r_3',
  columns: ['departement', 'cout'],
  types: ['VARCHAR', 'DOUBLE'],
  rows: [['Plateau', 10], ['Zou', 4.5], ['Plateau', 12], ['Zou', 6], ['Mono', 7], ['Mono', 9]]
}

function parses(program: string) {
  const parsed = parseUi(substitute(program, { r_3: result }), { streaming: false })
  expect(parsed.errors).toEqual([])
  expect(parsed.root).not.toBeNull()
  return parsed.root!
}

describe('the analysis charts', () => {
  it('are drawn by the app', () => {
    for (const name of ['BoxPlot', 'ECDF', 'QQPlot', 'ErrorBars', 'Tabs', 'Accordion', 'Histogram', 'Heatmap']) expect(DRAWN_COMPONENTS).toContain(name)
  })
  it('parse from the references the model writes, with the cells put in by the page', () => {
    const box = parses('root = BoxPlot(distinct("r_3", "departement"), groups("r_3", "departement", "cout"), "Cost by department", "", "FCFA", null)')
    expect(box.name).toBe('BoxPlot')
    expect(box.props.groups).toEqual(['Plateau', 'Zou', 'Mono'])
    expect(box.props.values).toEqual([[10, 12], [4.5, 6], [7, 9]])
    expect(parses('root = ECDF([Series("Cost", data("r_3", "cout"))], "Cumulative cost")').name).toBe('ECDF')
    expect(parses('root = QQPlot(data("r_3", "cout"), "Normality")').name).toBe('QQPlot')
    expect(parses('root = ErrorBars(["A", "B"], [0.4, 0.5], [0.3, 0.42], [0.5, 0.6], "Rate", "", "", 0.45)').name).toBe('ErrorBars')
    expect(parses('root = Histogram(data("r_3", "cout"), 5, "Cost", "FCFA", null, true, true)').props.density).toBe(true)
    expect(parses('root = Heatmap(["a", "b"], ["a", "b"], [[1, -0.4], [-0.4, 1]], "Correlation", null, 2, true, 0)').props.diverging).toBe(true)
  })
  it('lay out tabs and an accordion', () => {
    expect(parses('root = Tabs([Tab("One", [Markdown("a")]), Tab("Two", [Markdown("b")])])').name).toBe('Tabs')
    expect(parses('root = Accordion([Section("A", [Markdown("a")]), Section("B", [Markdown("b")])])').name).toBe('Accordion')
  })
})
