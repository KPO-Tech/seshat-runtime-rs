import { describe, expect, it } from 'vitest'
import { drivesTheBrowser, drivesTheTabs, firstBrowsing } from './useConversationPanels'

describe('a turn that takes the agent\'s tab to its conversation', () => {
  const call = (name: string) => ({ type: 'tool_use', name })

  it('has called a tool of the Playwright server, which drives the panel\'s tabs', () => {
    expect(drivesTheTabs([{ type: 'text' }, call('bash'), call('mcp__playwright__browser_snapshot')])).toBe(true)
  })

  it('has called no other, the app\'s own browser tools included, which drive a browser of the host', () => {
    expect(drivesTheTabs([])).toBe(false)
    for (const name of ['browser_navigate', 'browser_click', 'mcp__firefox__browser_navigate', 'mcp__playwright__other']) {
      expect(drivesTheTabs([call(name)]), name).toBe(false)
    }
    expect(drivesTheTabs([{ type: 'text', name: 'mcp__playwright__browser_click' }])).toBe(false)
  })
})

describe('the call the browser panel opens at', () => {
  it('is the first of the turn that drives the browser, whatever came before and after', () => {
    const call = (id: string, name: string) => ({ type: 'tool_use', id, name })
    const turn = [
      { type: 'text' },
      call('1', 'bash'),
      call('2', 'mcp__playwright__browser_navigate'),
      { type: 'tool_result', id: '2' },
      call('3', 'mcp__playwright__browser_click')
    ]
    expect(firstBrowsing(turn)).toBe('2')
    expect(firstBrowsing(turn.slice(0, 2))).toBeUndefined()
    expect(firstBrowsing([])).toBeUndefined()
  })
})

describe('the tools that open the browser panel', () => {
  it('are the app\'s own browser tools and the Playwright server\'s', () => {
    for (const name of ['browser_navigate', 'browser_click', 'mcp__playwright__browser_navigate', 'mcp__playwright__browser_run_code_unsafe']) {
      expect(drivesTheBrowser(name), name).toBe(true)
    }
  })

  it('are no other tool, nor a browser of another server, which does not drive these tabs', () => {
    for (const name of ['bash', 'web_fetch', 'mcp__playwright__other', 'mcp__firefox__browser_navigate', 'mcp__github__get_me', undefined]) {
      expect(drivesTheBrowser(name), String(name)).toBe(false)
    }
  })
})
