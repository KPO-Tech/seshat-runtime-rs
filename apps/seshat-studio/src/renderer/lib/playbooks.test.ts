import { describe, expect, it } from 'vitest'
import { plainId, playbookProblems, runOf, stepLabel, type Playbook, type PlaybookRun } from './playbooks'

const book: Playbook = {
  id: 'page',
  name: 'Page',
  steps: [
    { id: 'plan', kind: 'role', role: 'ada', instruction: 'Plan it.' },
    { id: 'build', kind: 'role', role: 'nia', instruction: 'Build it.', once: true },
    { id: 'ok', kind: 'gate', question: 'Good?', back_to: 'build' },
  ],
}

describe('plainId', () => {
  it('makes a plain id from a name and steps around the ids taken', () => {
    expect(plainId('Revue finale !')).toBe('revue-finale')
    expect(plainId('Plan', ['plan'])).toBe('plan-2')
    expect(plainId('***')).toBe('step')
  })
})

describe('playbookProblems', () => {
  it('takes a playbook the host would take', () => {
    expect(playbookProblems(book, ['ada', 'nia'])).toEqual([])
  })
  it('names what the host would refuse', () => {
    expect(playbookProblems({ ...book, name: ' ', steps: [] }, ['ada'])).toEqual(['name', 'noSteps'])
    expect(playbookProblems(book, ['ada'])).toEqual(['role'])
    const forward: Playbook = { ...book, steps: [{ id: 'ok', kind: 'gate', question: 'Go?', back_to: 'plan' }, book.steps[0]] }
    expect(playbookProblems(forward, ['ada', 'nia'])).toEqual(['backTo'])
    const twice: Playbook = { ...book, steps: [book.steps[0], { id: 'plan', kind: 'role', role: 'ada', instruction: '' }] }
    expect(playbookProblems(twice, ['ada'])).toEqual(['sameStep', 'text'])
  })
})

describe('runOf', () => {
  const run = { id: 'pb2' } as PlaybookRun
  it('finds the run the host writes about to the person', () => {
    expect(runOf({ from: 'host', to: 'person', body: 'Playbook run `pb2` (Page) waits for you at the step `ok`: Good?' }, [run])?.id).toBe('pb2')
  })
  it('gives nothing for an agent or another message', () => {
    expect(runOf({ from: 'ada', to: 'person', body: 'Playbook run `pb2` (Page) is done.' }, [run])).toBeNull()
    expect(runOf({ from: 'host', to: 'person', body: 'Meeting `mt1` (x) was closed by `ada`.' }, [run])).toBeNull()
  })
})

describe('stepLabel', () => {
  it('says whose turn a role step is', () => {
    expect(stepLabel(book, 'build', (id) => id.toUpperCase())).toBe('build · NIA')
    const named: Playbook = { ...book, steps: [{ id: 'nia-2', kind: 'role', role: 'nia', instruction: 'x' }] }
    expect(stepLabel(named, 'nia-2', (id) => id.toUpperCase())).toBe('NIA')
    expect(stepLabel(book, 'ok', (id) => id)).toBe('ok')
    expect(stepLabel(undefined, 'gone', (id) => id)).toBe('gone')
  })
})
