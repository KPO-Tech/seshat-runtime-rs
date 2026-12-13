import { describe, expect, it } from 'vitest'
import { authorizationOf } from './authorization'

const choices = (...labels: string[]) => labels.map((label) => ({ label }))
const request = (authorization: unknown, labels: string[]) => ({
  options: choices(...labels),
  metadata: { prompt_id: 'p1', tool_name: 'authorization', authorization },
})

describe('what a permission asks', () => {
  it('reads a fourth answer, "always for this folder", between the conversation and no', () => {
    const asked = authorizationOf(
      request(
        { kind: 'places', places: [{ path: '/srv/notes', write: true }], reason: null, runs_later: false, shared: false },
        ['turn', 'conversation', 'always', 'no'],
      ),
    )
    expect(asked).toMatchObject({ allow: 'turn', allowConversation: 'conversation', allowAlways: 'always', deny: 'no' })
  })

  it('reads the places, and the three answers in their order', () => {
    const asked = authorizationOf(
      request(
        {
          kind: 'places',
          places: [{ path: 'D:\\Data', write: true }, { path: '/srv/notes', write: false }],
          reason: null,
          runs_later: true,
          shared: false,
        },
        ['turn', 'conversation', 'no'],
      ),
    )
    expect(asked).toEqual({
      promptId: 'p1',
      about: {
        kind: 'places',
        places: [{ path: 'D:\\Data', write: true }, { path: '/srv/notes', write: false }],
        reason: null,
        runsLater: true,
        shared: false,
      },
      allow: 'turn',
      allowConversation: 'conversation',
      deny: 'no',
    })
  })

  it('reads a command and a code, allowed once or not', () => {
    for (const kind of ['outside_sandbox', 'browser_code'] as const) {
      const asked = authorizationOf(request({ kind, code: 'x', language: 'bash', reason: 'why' }, ['once', 'no']))
      expect(asked).toEqual({ promptId: 'p1', about: { kind, code: 'x', language: 'bash', reason: 'why' }, allow: 'once', deny: 'no' })
    }
  })

  it('reads a milestone to mark reached, yes or no', () => {
    const asked = authorizationOf(request({ kind: 'milestone_reached', title: 'A first version', reason: 'all done' }, ['yes', 'no']))
    expect(asked?.about).toEqual({ kind: 'milestone_reached', title: 'A first version', reason: 'all done' })
    expect(authorizationOf(request({ kind: 'milestone_reached', reason: 'all done' }, ['yes', 'no']))).toBeNull()
  })

  it('reads a card to mark done, yes or no', () => {
    const asked = authorizationOf(request({ kind: 'card_done', title: 'The study', reason: 'read' }, ['yes', 'no']))
    expect(asked).toEqual({ promptId: 'p1', about: { kind: 'card_done', title: 'The study', reason: 'read' }, allow: 'yes', deny: 'no' })
    expect(authorizationOf(request({ kind: 'card_done', reason: 'read' }, ['yes', 'no']))).toBeNull()
    expect(authorizationOf(request({ kind: 'card_done', title: 'x', reason: 'y' }, ['a', 'b', 'c']))).toBeNull()
  })

  it('takes for a plain question what it cannot draw whole', () => {
    const places = { kind: 'places', places: [{ path: '/a', write: false }] }
    // Choices of another number than the kind's: which button would answer what is not known.
    expect(authorizationOf(request(places, ['once', 'no']))).toBeNull()
    expect(authorizationOf(request({ kind: 'browser_code', code: 'x', reason: 'y' }, ['turn', 'conversation', 'no']))).toBeNull()
    // A kind of later times, a place that cannot be read (never one place fewer than asked), no code, no prompt.
    expect(authorizationOf(request({ kind: 'network' }, ['once', 'no']))).toBeNull()
    expect(authorizationOf(request({ kind: 'places', places: [] }, ['a', 'b', 'c']))).toBeNull()
    expect(
      authorizationOf(request({ kind: 'places', places: [{ path: '/a', write: false }, { path: '/b' }] }, ['a', 'b', 'c'])),
    ).toBeNull()
    expect(authorizationOf(request({ kind: 'outside_sandbox', reason: 'y' }, ['once', 'no']))).toBeNull()
    expect(authorizationOf({ options: choices('a', 'b', 'c'), metadata: { authorization: places } })).toBeNull()
    expect(authorizationOf({ options: choices('Lyon', 'Paris'), metadata: { prompt_id: 'p1' } })).toBeNull()
  })
})
