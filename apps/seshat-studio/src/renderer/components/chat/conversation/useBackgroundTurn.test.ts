import { describe, expect, it } from 'vitest'
import { nextPoll } from './useBackgroundTurn'

describe('following a turn the host runs without this page', () => {
  it('reads the session again while a turn runs that this page does not stream, and stops when it ends', () => {
    expect(nextPoll(true, false)).toBe(3000)
    expect(nextPoll(false, false)).toBeNull()
    expect(nextPoll(undefined, false)).toBeNull()
  })

  it('leaves a turn this page streams to its own stream', () => {
    expect(nextPoll(true, true)).toBeNull()
  })
})
