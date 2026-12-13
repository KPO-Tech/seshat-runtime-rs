import { describe, expect, it } from 'vitest'
import { FOLLOW_DISTANCE, JUMP_DISTANCE, followAfterScroll, isAway, shouldScrollOnOpen } from './followScroll'

describe('where a conversation is read from', () => {
  it('is opened at its latest message, once, when its messages first arrive', () => {
    expect(shouldScrollOnOpen(false, 0)).toBe(false) // nothing to show yet
    expect(shouldScrollOnOpen(false, 21)).toBe(true) // the messages arrived: go to the end
    expect(shouldScrollOnOpen(true, 22)).toBe(false) // then the reader's own place is kept
  })

  it('offers the way back down only when the end is far', () => {
    expect(isAway(0)).toBe(false)
    expect(isAway(JUMP_DISTANCE)).toBe(false)
    expect(isAway(JUMP_DISTANCE + 1)).toBe(true)
    expect(JUMP_DISTANCE).toBeGreaterThan(FOLLOW_DISTANCE)
  })

  it('keeps following the end until the reader moves up away from it', () => {
    expect(followAfterScroll(true, { top: 100, lastTop: 100, distance: 500 })).toBe(true)
    expect(followAfterScroll(true, { top: 90, lastTop: 100, distance: 500 })).toBe(false)
    expect(followAfterScroll(false, { top: 200, lastTop: 100, distance: 10 })).toBe(true)
  })
})
