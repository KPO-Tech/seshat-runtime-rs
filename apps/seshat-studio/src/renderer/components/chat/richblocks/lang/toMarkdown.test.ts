import { describe, expect, it } from 'vitest'
import { copyableMarkdown, uiToMarkdown } from './toMarkdown'

describe('uiToMarkdown', () => {
  it('turns a table into a Markdown table, escaping pipes', () => {
    const md = uiToMarkdown('root = Table([Col("Tool"), Col("Cost", "number")], rows, "Two tools")\nrows = [["A|B", 10], ["C", 25]]')
    expect(md).toBe('**Two tools**\n\n| Tool | Cost |\n| --- | --- |\n| A\\|B | 10 |\n| C | 25 |')
  })

  it('turns key figures into a small table', () => {
    const md = uiToMarkdown('root = MetricRow([Metric("Users", 250, "+5", "up"), Metric("Apps", 32)])')
    expect(md).toBe('| Users | Apps |\n| --- | --- |\n| 250 (↑+5) | 32 |')
  })

  it('turns steps, callouts and links', () => {
    expect(uiToMarkdown('root = Steps([Step("One", "a"), Step("Two")])')).toBe('1. One – a\n2. Two')
    expect(uiToMarkdown('root = Callout("warning", "Careful", "Back up first")')).toBe('> **Warning – Careful**\n>\n> Back up first')
    expect(uiToMarkdown('root = Link("Docs", "https://example.com")')).toBe('[Docs](https://example.com)')
  })

  it('turns a chart into its data', () => {
    const md = uiToMarkdown('root = BarChart(["Q1", "Q2"], [Series("Sales", [1, 2])])')
    expect(md).toBe('|  | Sales |\n| --- | --- |\n| Q1 | 1 |\n| Q2 | 2 |')
  })

  it('turns an architecture into a nested list with its flows', () => {
    const md = uiToMarkdown('root = Architecture([core, host], [Flow("core", "host", "calls")])\ncore = Panel([Item("Memory", null, "store")], "Core")\nhost = Panel([Item("Files")], "Host")')
    expect(md).toContain('- **Core**\n  - Memory – store')
    expect(md).toContain('- Core → Host (calls)')
  })

  it('marks the status of a workflow step and keeps the branch labels', () => {
    const md = uiToMarkdown(
      [
        'root = Architecture([a, q, b], [Flow("a", "q"), Flow("q", "b", "Yes", false, null, "green")])',
        'a = Item("Test", null, null, true, null, null, "done")',
        'q = Item("Bugs?", null, null, false, null, "decision")',
        'b = Item("Report", null, null, false, null, null, "todo")'
      ].join('\n')
    )
    expect(md).toContain('- ✅ Test')
    expect(md).toContain('- ☐ Report')
    expect(md).toContain('- Bugs?')
    expect(md).toContain('- Bugs? → Report (Yes)')
  })

  it('keeps the texts of a component with no rule', () => {
    const md = uiToMarkdown('root = Features([Feature("Fast", "Very quick")])')
    expect(md).toContain('Fast')
    expect(md).toContain('Very quick')
  })

  it('returns null when nothing is drawable', () => {
    expect(uiToMarkdown('nonsense')).toBeNull()
  })
})

describe('copyableMarkdown', () => {
  it('replaces the block and keeps the rest', () => {
    const text = 'Intro\n```seshat-ui\nroot = Link("Docs", "https://example.com")\n```\nOutro'
    const out = copyableMarkdown(text)
    expect(out).toContain('Intro')
    expect(out).toContain('[Docs](https://example.com)')
    expect(out).toContain('Outro')
    expect(out).not.toContain('seshat-ui')
  })

  it('leaves an unreadable block as written', () => {
    const text = '```seshat-ui\nnonsense\n```'
    expect(copyableMarkdown(text)).toBe(text)
  })
})
