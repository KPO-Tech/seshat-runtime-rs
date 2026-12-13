import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { StreamingBlock } from '@renderer/components/chat/state/sessionTypes'

// The presenter lets a long delta out over frames. Without a window nothing is running an animation frame, so it falls back to
// a timer on its own (streamPresenter.ts); the person is never scrolling here.
vi.mock('@renderer/lib/scrollActivity', () => ({ isScrolling: () => false }))

import { StreamPresenter } from './streamPresenter'

const answer = (value: string): StreamingBlock[] => [{ type: 'text', index: 0, text: value }]

const textOf = (blocks: StreamingBlock[] | undefined): string => {
  const block = blocks?.[0]
  return block?.type === 'text' ? block.text : ''
}

describe('StreamPresenter', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('shows a short delta as it comes', () => {
    const published: StreamingBlock[][] = []
    const presenter = new StreamPresenter((blocks) => published.push(blocks))
    presenter.update(answer('hi'))
    vi.advanceTimersByTime(16)
    expect(published).toHaveLength(1)
    expect(textOf(published[0])).toBe('hi')
  })

  it('lets a long delta out over frames instead of in one burst', () => {
    const published: StreamingBlock[][] = []
    const presenter = new StreamPresenter((blocks) => published.push(blocks))
    const full = 'a'.repeat(200)
    presenter.update(answer(full))

    vi.advanceTimersByTime(16)
    expect(textOf(published[0])).not.toBe(full)
    expect(textOf(published[0]).length).toBeGreaterThan(0)

    vi.advanceTimersByTime(16 * 40)
    expect(textOf(published[published.length - 1])).toBe(full)
  })

  it('flush shows the whole answer at once and stops the frames', () => {
    const published: StreamingBlock[][] = []
    const presenter = new StreamPresenter((blocks) => published.push(blocks))
    const full = 'b'.repeat(200)
    presenter.update(answer(full))

    presenter.flush()
    expect(textOf(published[published.length - 1])).toBe(full)

    const afterFlush = published.length
    vi.advanceTimersByTime(100)
    expect(published).toHaveLength(afterFlush)
  })

  it('drain waits until the whole answer is on the screen', async () => {
    const published: StreamingBlock[][] = []
    const presenter = new StreamPresenter((blocks) => published.push(blocks))
    const full = 'c'.repeat(200)
    presenter.update(answer(full))

    const drained = presenter.drain()
    await vi.advanceTimersByTimeAsync(16 * 40)
    await expect(drained).resolves.toBeUndefined()
    expect(textOf(published[published.length - 1])).toBe(full)
  })

  it('drain resolves at once when nothing is pending', async () => {
    const presenter = new StreamPresenter(() => undefined)
    presenter.update(answer('ok'))
    presenter.flush()
    await expect(presenter.drain()).resolves.toBeUndefined()
  })
})
