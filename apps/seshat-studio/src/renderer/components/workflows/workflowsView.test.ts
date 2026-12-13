import { describe, expect, it } from 'vitest'
import type { StepKind, Workflow } from '@renderer/components/chat/workflow/runTypes'
import { arrange, countFilters, hasPlan, opensPullRequest } from './workflowsView'

const make = (id: string, name: string, description: string, kinds: StepKind[]): Workflow => ({
  id,
  name,
  description,
  icon: 'idea',
  max_rounds: 2,
  edges: [],
  steps: kinds.map((kind) => ({ kind, preset: null, writes: false, instruction: '', prompt: null, access: 'agent', tools: [], given: [], ends: '' }))
})

const idea = make('idea_to_pr', 'Idea to pull request', 'A plan you approve, then a pull request.', ['plan', 'build', 'checks', 'review', 'pull_request', 'merge'])
const quick = make('quick_change', 'Quick change', 'The build, the checks, then a review.', ['build', 'checks', 'review'])
const names: Record<string, string> = { plan: 'Plan', build: 'Build', checks: 'Checks', review: 'Review', pull_request: 'Pull request', merge: 'Merge' }
const stepName = (kind: string) => names[kind] ?? kind
const ask = (query: string, filter: 'all' | 'pull_request' | 'in_place' = 'all', sort: 'name' | 'steps' = 'name') =>
  arrange([quick, idea], { query, filter, sort }, stepName).map((w) => w.id)

describe('what a workflow is', () => {
  it('opens a pull request when it has the step, and has a plan when it has that step', () => {
    expect([opensPullRequest(idea), opensPullRequest(quick)]).toEqual([true, false])
    expect([hasPlan(idea), hasPlan(quick)]).toEqual([true, false])
  })

  it('counts each filter, the two sides adding up to all', () => {
    expect(countFilters([idea, quick])).toEqual({ all: 2, pull_request: 1, in_place: 1 })
    expect(countFilters([])).toEqual({ all: 0, pull_request: 0, in_place: 0 })
  })
})

describe('the workflows the page shows', () => {
  it('lists them all by name, or by their number of steps, the longer first', () => {
    expect(ask('')).toEqual(['idea_to_pr', 'quick_change'])
    expect(ask('', 'all', 'steps')).toEqual(['idea_to_pr', 'quick_change'])
    // Same number of steps: by name.
    const tie = [make('b', 'Beta', '', ['build']), make('a', 'Alpha', '', ['build'])]
    expect(arrange(tie, { query: '', filter: 'all', sort: 'steps' }, stepName).map((w) => w.id)).toEqual(['a', 'b'])
  })

  it('filters by how a workflow ends', () => {
    expect(ask('', 'pull_request')).toEqual(['idea_to_pr'])
    expect(ask('', 'in_place')).toEqual(['quick_change'])
  })

  it('searches the name, the description and the steps, in any case, every word having to be found', () => {
    expect(ask('QUICK')).toEqual(['quick_change'])
    expect(ask('approve')).toEqual(['idea_to_pr'])
    expect(ask('merge')).toEqual(['idea_to_pr'])
    expect(ask('review checks')).toEqual(['idea_to_pr', 'quick_change'])
    expect(ask('plan merge')).toEqual(['idea_to_pr'])
    expect(ask('nothing like this')).toEqual([])
    expect(ask('  ')).toEqual(['idea_to_pr', 'quick_change'])
  })

  it('combines the filter and the search', () => {
    expect(ask('review', 'in_place')).toEqual(['quick_change'])
    expect(ask('merge', 'in_place')).toEqual([])
  })
})
