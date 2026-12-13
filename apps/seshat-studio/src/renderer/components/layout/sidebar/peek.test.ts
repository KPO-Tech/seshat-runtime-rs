import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPeek, HIDE_AFTER, SHOW_AFTER } from './peek'

describe('a panel peeked at', () => {
  const told: boolean[] = []
  beforeEach(() => {
    told.length = 0
    vi.useFakeTimers()
  })
  afterEach(() => vi.useRealTimers())

  it('shows after the mouse stayed a moment, and not when it only passes', () => {
    const peek = createPeek((shown) => told.push(shown))
    peek.enter()
    vi.advanceTimersByTime(SHOW_AFTER - 1)
    peek.leave()
    vi.advanceTimersByTime(10_000)
    expect(told).toEqual([])
    peek.enter()
    vi.advanceTimersByTime(SHOW_AFTER)
    expect(told).toEqual([true])
  })

  it('stays while the mouse crosses from the caller to it, and goes after it left', () => {
    const peek = createPeek((shown) => told.push(shown))
    peek.enter()
    vi.advanceTimersByTime(SHOW_AFTER)
    peek.leave()
    vi.advanceTimersByTime(HIDE_AFTER - 1)
    peek.enter()
    vi.advanceTimersByTime(10_000)
    expect(told).toEqual([true])
    peek.leave()
    vi.advanceTimersByTime(HIDE_AFTER)
    expect(told).toEqual([true, false])
  })

  it('goes at once when closed, and a waiting show is given up', () => {
    const peek = createPeek((shown) => told.push(shown))
    peek.enter()
    peek.close()
    vi.advanceTimersByTime(10_000)
    expect(told).toEqual([])
    peek.enter()
    vi.advanceTimersByTime(SHOW_AFTER)
    peek.close()
    expect(told).toEqual([true, false])
    peek.close()
    peek.leave()
    vi.advanceTimersByTime(10_000)
    expect(told).toEqual([true, false])
  })
})
