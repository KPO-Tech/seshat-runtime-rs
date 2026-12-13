// A measure, not a unit test: how well do models write the `seshat-ui` blocks they are taught? With
// `SESHAT_UI_SAMPLES=<file>` (a JSON list of `{ prompt, text }`: the answers of real turns), every fenced `seshat-ui` block
// of the answers goes through the parser the chat draws with, and the report says how many blocks were drawable, how many
// fell back to raw text, and which errors the drawable ones carried. Without the variable it checks only the extraction.
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { parseUi } from './lang/parseUi'
import { allNodes } from './lang/vars'
import type { UiNode } from './lang/types'

/** The code of every fenced `seshat-ui` block of an answer, a block left open at the end of the text included. */
export function uiBlocks(text: string): string[] {
  const blocks: string[] = []
  const fence = /```seshat-ui[^\n]*\n([\s\S]*?)(?:```|$)/g
  for (let match = fence.exec(text); match; match = fence.exec(text)) blocks.push(match[1])
  return blocks
}

type Sample = { prompt: string; text: string }

/** Components that only hold or decorate others: they say nothing of what a block shows. */
const GLUE = new Set(['Stack', 'Card', 'Section', 'Separator', 'Heading', 'Markdown', 'Badge', 'Col', 'ColGroup', 'Row', 'Cell', 'Item', 'Panel', 'Flow', 'Metric', 'Step', 'TimelineItem', 'Series', 'Source', 'Tab', 'Question', 'Flash'])

/** What a block mainly shows: the components that are not glue, sorted, e.g. `Architecture` or `MetricRow+Table`. */
export function shapeOf(root: UiNode): string {
  const kinds = new Set<string>()
  for (const node of allNodes(root)) if (!GLUE.has(node.name)) kinds.add(node.name)
  if (kinds.size === 0) kinds.add(root.name)
  return [...kinds].sort().join('+')
}

/** How varied a set of blocks is: the distinct shapes, the share of the commonest one, and the new parts of a workflow drawing. */
export function diversityOf(codes: string[]) {
  const shapes = new Map<string, number>()
  let status = 0
  let decision = 0
  let tonedFlow = 0
  for (const code of codes) {
    const { root } = parseUi(code, { streaming: false })
    if (!root) continue
    const shape = shapeOf(root)
    shapes.set(shape, (shapes.get(shape) ?? 0) + 1)
    for (const node of allNodes(root)) {
      if (node.name === 'Item' && node.props.status) status++
      if (node.name === 'Item' && node.props.shape === 'decision') decision++
      if (node.name === 'Flow' && node.props.tone) tonedFlow++
    }
  }
  const total = [...shapes.values()].reduce((sum, n) => sum + n, 0)
  const top = [...shapes.entries()].sort((a, b) => b[1] - a[1])
  return {
    drawable: total,
    distinctShapes: shapes.size,
    commonestShare: total === 0 ? 0 : Number((top[0][1] / total).toFixed(2)),
    shapes: Object.fromEntries(top),
    newParts: { status, decision, tonedFlow }
  }
}

describe('uiBlocks', () => {
  it('finds the fenced blocks, and one left open', () => {
    const text = 'a\n```seshat-ui\nroot = Stack([])\n```\nb\n```seshat-ui\nroot = Card("x")'
    expect(uiBlocks(text)).toEqual(['root = Stack([])\n', 'root = Card("x")'])
    expect(uiBlocks('no block ```js\nx\n```')).toEqual([])
  })
})

describe('diversityOf', () => {
  it('counts the shapes and the new parts of a workflow drawing', () => {
    const report = diversityOf([
      'root = Table([Col("A")], [["x"]])',
      'root = Table([Col("A")], [["y"]])',
      [
        'root = Architecture([a, q], [Flow("a", "q", "Yes", false, null, "green")])',
        'a = Item("A", null, null, true, null, null, "done")',
        'q = Item("Q?", null, null, false, null, "decision")'
      ].join(String.fromCharCode(10)),
      'nonsense'
    ])
    expect(report.drawable).toBe(3)
    expect(report.distinctShapes).toBe(2)
    expect(report.commonestShare).toBe(0.67)
    expect(report.newParts).toEqual({ status: 1, decision: 1, tonedFlow: 1 })
  })
})

describe('the samples', () => {
  it('are measured when a file is given', () => {
    const file = process.env.SESHAT_UI_SAMPLES
    if (!file) return
    const samples = JSON.parse(readFileSync(file, 'utf8')) as Sample[]
    const rows = samples.map((sample) => {
      const blocks = uiBlocks(sample.text)
      const results = blocks.map((code) => parseUi(code, { streaming: false }))
      return {
        prompt: sample.prompt.slice(0, 60),
        blocks: blocks.length,
        drawable: results.filter((result) => result.root).length,
        errors: results.flatMap((result) => result.errors.map((error) => `${error.code}: ${error.message}`.slice(0, 110))),
        chars: sample.text.length
      }
    })
    const total = rows.reduce((sum, row) => sum + row.blocks, 0)
    const drawable = rows.reduce((sum, row) => sum + row.drawable, 0)
    const codes = new Map<string, number>()
    for (const row of rows) for (const error of row.errors) codes.set(error.split(':')[0], (codes.get(error.split(':')[0]) ?? 0) + 1)
    console.log('UI-REPORT ' + JSON.stringify({ answers: rows.length, answersWithBlock: rows.filter((r) => r.blocks > 0).length, blocks: total, drawable, errorCodes: Object.fromEntries(codes), diversity: diversityOf(samples.flatMap((sample) => uiBlocks(sample.text))), rows }, null, 1))
  })
})
