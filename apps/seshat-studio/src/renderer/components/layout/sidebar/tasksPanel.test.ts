import { describe, expect, it } from 'vitest'
import { foldForPage, foldsTasksPanel, restoreAfterPage, type PanelState } from './tasksPanel'

const open: PanelState = { collapsed: false, foldedByPage: false, choice: false, compact: false }

describe('which pages fold the tasks panel', () => {
  it('keeps it on the home, on the Analytics home and on a conversation', () => {
    for (const path of ['/', '/analytics', '/conversation/abc']) expect(foldsTasksPanel(path)).toBe(false)
  })

  it('folds it on every other page: a project\'s own, the list of projects, skills, plugins, workflows, the store, knowledge, admin', () => {
    for (const path of ['/projects/p1', '/projects/p%201', '/skills', '/skills/web-search', '/plugins', '/workflows', '/workflows/idea_to_pr', '/projects', '/store', '/knowledge/ask', '/admin/users']) {
      expect(foldsTasksPanel(path)).toBe(true)
    }
  })
})

describe('the panel as pages fold and give it back', () => {
  it('is folded by a page and comes back when a page that keeps it is opened', () => {
    const onPage = foldForPage(open)
    expect(onPage).toEqual({ collapsed: true, foldedByPage: true, choice: false, compact: false })
    expect(restoreAfterPage(onPage)).toEqual(open)
  })

  it('gives back the person\'s own choice: a panel they keep folded stays folded', () => {
    const folded: PanelState = { ...open, collapsed: true, choice: true }
    // Already folded: the page did not fold it, so it has nothing to give back.
    expect(foldForPage(folded)).toEqual(folded)
    expect(restoreAfterPage(foldForPage(folded))).toEqual(folded)
  })

  it('leaves a panel the person opened on the page as they left it, and a compact window keeps it folded', () => {
    // The store clears `foldedByPage` when the person opens the panel (their action takes over): the page's fold is forgotten.
    const reopened: PanelState = { ...foldForPage(open), collapsed: false, foldedByPage: false }
    expect(reopened).toEqual({ collapsed: false, foldedByPage: false, choice: false, compact: false })
    expect(restoreAfterPage(reopened)).toEqual(reopened)
    const compact: PanelState = { ...open, compact: true }
    expect(restoreAfterPage(foldForPage(compact)).collapsed).toBe(true)
  })

  it('does not forget that a page folded it when the effect runs twice', () => {
    const once = foldForPage(open)
    expect(foldForPage(once)).toEqual(once)
    expect(restoreAfterPage(foldForPage(once))).toEqual(open)
  })
})
