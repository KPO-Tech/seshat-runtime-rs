import { describe, expect, it } from 'vitest'
import { takeFinishedTurn, turnBegan, turnRunningChanged } from './turnClock'

describe('the clock of a turn', () => {
  it('measures a turn from its start to its end, however long it ran', () => {
    turnRunningChanged('a', true, 1_000)
    expect(turnBegan('a')).toBe(1_000)
    // Nothing is drawn meanwhile: the clock does not depend on a header.
    turnRunningChanged('a', false, 1_000 + 3_600_000)
    expect(turnBegan('a')).toBeUndefined()
    expect(takeFinishedTurn('a')).toBe(3_600)
    expect(takeFinishedTurn('a')).toBeUndefined()
  })

  it('keeps the first start when the flag is set again during the turn', () => {
    turnRunningChanged('b', true, 10_000)
    turnRunningChanged('b', true, 40_000)
    turnRunningChanged('b', false, 70_000)
    expect(takeFinishedTurn('b')).toBe(60)
  })

  it('counts at least a second, and ignores an end that had no start', () => {
    turnRunningChanged('c', true, 5_000)
    turnRunningChanged('c', false, 5_100)
    expect(takeFinishedTurn('c')).toBe(1)
    turnRunningChanged('d', false, 9_000)
    expect(takeFinishedTurn('d')).toBeUndefined()
  })

  it('keeps conversations apart, and forgets the last turn when a new one starts', () => {
    turnRunningChanged('e', true, 0)
    turnRunningChanged('f', true, 0)
    turnRunningChanged('e', false, 20_000)
    expect(turnBegan('f')).toBe(0)
    turnRunningChanged('e', true, 30_000)
    expect(takeFinishedTurn('e')).toBeUndefined()
    turnRunningChanged('f', false, 5_000)
    expect(takeFinishedTurn('f')).toBe(5)
  })
})
