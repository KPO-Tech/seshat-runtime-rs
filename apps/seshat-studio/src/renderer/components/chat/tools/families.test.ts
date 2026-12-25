import { describe, expect, it } from 'vitest'
import { familyOf, fitChips, isAgentControl, summarizeRun } from './families'

const tool = (name: string, bad = false) => ({ kind: 'tool' as const, tool: { name }, bad })
const thought = { kind: 'thinking' as const }
const failed = (item: { bad: boolean }) => item.bad

describe('familyOf', () => {
  it('puts the tools of one kind of work in one family', () => {
    expect(['web_search', 'web_fetch'].map(familyOf)).toEqual(['web', 'web'])
    expect(['memory_search', 'session_search', 'session_read'].map(familyOf)).toEqual(['memory', 'memory', 'memory'])
    expect(['agent', 'wait_agent', 'list_agents', 'close_agent'].map(familyOf)).toEqual(['agents', 'agents', 'agents', 'agents'])
    expect(['read_file', 'list_directory', 'write_file', 'edit_file', 'grep'].map(familyOf).every((family) => family === 'files')).toBe(true)
    expect(['bash', 'job_output', 'monitor'].map(familyOf)).toEqual(['commands', 'commands', 'commands'])
    expect(familyOf('run_outside_sandbox')).toBe('commands')
    expect(['browser_click', 'mcp__playwright__browser_navigate'].map(familyOf)).toEqual(['browser', 'browser'])
    expect(
      ['board_read', 'board_add_card', 'board_update_card', 'board_move_card', 'board_add_milestone', 'board_update_milestone', 'board_set_brief'].every((name) => familyOf(name) === 'board'),
    ).toBe(true)
    expect(familyOf('present_artifact')).toBe('other')
    expect(['mcp__analytics__query', 'mcp__analytics__import_files'].map(familyOf)).toEqual(['analysis', 'analysis'])
  })

  it('knows the controls over an agent', () => {
    expect(isAgentControl('wait_agent')).toBe(true)
    expect(isAgentControl('agent')).toBe(false)
  })
})

describe('summarizeRun', () => {
  it('counts by family in the order work goes, thoughts apart, an agent once whatever its waits', () => {
    const items = [
      tool('session_search'),
      thought,
      tool('web_search'),
      tool('web_fetch'),
      tool('web_fetch', true),
      thought,
      tool('agent'),
      tool('agent'),
      tool('wait_agent'),
      tool('wait_agent', true),
      tool('bash')
    ]
    const summary = summarizeRun(items, failed)
    expect(summary.chips.map((chip) => [chip.family, chip.count, chip.failed])).toEqual([
      ['memory', 1, 0],
      ['web', 3, 1],
      ['commands', 1, 0],
      ['agents', 2, 1]
    ])
    expect(summary.failed).toBe(2)
    expect(summary.thoughts).toBe(2)
    expect(summary.steps).toBe(9)
  })
})

describe('fitChips', () => {
  const chips = ['memory', 'web', 'files', 'commands', 'agents'].map((family, index) => ({
    family: family as 'memory',
    count: 1,
    failed: family === 'agents' ? 1 : index === 99 ? 1 : 0
  }))

  it('shows them all when they fit', () => {
    expect(fitChips(chips, 5).hidden).toEqual([])
  })

  it('leaves the ones at the end out first, and never one with a failure', () => {
    const { shown, hidden } = fitChips(chips, 3)
    expect(shown.map((chip) => chip.family)).toEqual(['memory', 'web', 'agents'])
    expect(hidden.map((chip) => chip.family)).toEqual(['files', 'commands'])
  })
})
