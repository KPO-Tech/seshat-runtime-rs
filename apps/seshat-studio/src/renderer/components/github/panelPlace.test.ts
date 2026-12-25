// The GitHub panel among the side panels: its room, and what may take its place.
import { beforeEach, describe, expect, it } from 'vitest'
import { flattenRightPanels, useUIStore } from '@renderer/stores/ui'
import en from '@renderer/i18n/locales/en/github.json'
import fr from '@renderer/i18n/locales/fr/github.json'

const kinds = () => flattenRightPanels(useUIStore.getState().rightColumns).map((panel) => panel.kind)
const open = useUIStore.getState().openRightPanel

describe('the GitHub panel', () => {
  beforeEach(() => {
    useUIStore.setState({ rightColumns: [], maximizedPanelId: null, windowWidth: 1920, sidebarCollapsed: false })
  })

  it("opens as wide as the browser's panel", () => {
    open({ kind: 'browser', title: 'Browser', sessionId: 's' })
    const browser = useUIStore.getState().rightColumns[0].width
    useUIStore.setState({ rightColumns: [] })
    open({ kind: 'github', title: 'GitHub', sessionId: 's' })
    // 1920, less the rail and the tasks panel (312), half of what is left.
    expect(useUIStore.getState().rightColumns[0].width).toBe(804)
    expect(browser).toBe(804)
  })

  it('can still be dragged wider than any other panel', () => {
    open({ kind: 'github', title: 'GitHub', sessionId: 's' })
    useUIStore.getState().setRightPanelWidth(useUIStore.getState().rightColumns[0].id, 1100)
    expect(useUIStore.getState().rightColumns[0].width).toBe(1100)
  })

  it('is not replaced by what the agent opens, but is by the person and by a plan to approve', () => {
    open({ kind: 'github', title: 'GitHub', sessionId: 's' })
    for (const kind of ['browser', 'computer', 'artifact', 'knowledge'] as const) {
      open({ kind, title: kind, sessionId: 's', fromAgent: true })
    }
    expect(kinds()).toEqual(['github'])
    open({ kind: 'plan', title: 'Plan', sessionId: 's' })
    expect(kinds()).toEqual(['plan'])
  })

  it('leaves the agent its panels when GitHub is not open', () => {
    open({ kind: 'browser', title: 'Browser', sessionId: 's', fromAgent: true })
    expect(kinds()).toEqual(['browser'])
    expect(useUIStore.getState().rightColumns[0].panels[0]).not.toHaveProperty('fromAgent')
  })
})

describe('the page the agent is browsing', () => {
  const at = (windowWidth: number) => useUIStore.setState({ rightColumns: [], maximizedPanelId: null, windowWidth, sidebarCollapsed: false })

  it("keeps its place when the turn's task list would open the session's panel over it", () => {
    at(1536)
    open({ kind: 'browser', title: 'Browser', sessionId: 's', fromAgent: true })
    open({ kind: 'computer', title: 'Session', sessionId: 's', fromAgent: true })
    expect(kinds()).toEqual(['browser'])
    // The person still opens what they ask for.
    open({ kind: 'computer', title: 'Session', sessionId: 's' })
    expect(kinds()).toEqual(['computer'])
  })

  it('takes the place of a session panel opened before it', () => {
    at(1536)
    open({ kind: 'computer', title: 'Session', sessionId: 's', fromAgent: true })
    open({ kind: 'browser', title: 'Browser', sessionId: 's', fromAgent: true })
    expect(kinds()).toEqual(['browser'])
  })
})

function keys(words: object, under = ''): string[] {
  return Object.entries(words).flatMap(([key, value]) => (typeof value === 'string' ? [under + key] : keys(value as object, `${under}${key}.`)))
}

describe('the words of the panel', () => {
  it('are the same in French as in English', () => {
    expect(keys(fr).sort()).toEqual(keys(en).sort())
  })
})
