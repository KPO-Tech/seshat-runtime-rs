import { afterEach, describe, expect, it } from 'vitest'
import { readChoice, saveChoice } from './persistedChoice'

// The page's tests run with no window: a small storage stands in for the browser's.
function fakeStorage(initial: Record<string, string> = {}, broken = false) {
  const data = { ...initial }
  return {
    data,
    getItem: (key: string) => {
      if (broken) throw new Error('storage is blocked')
      return key in data ? data[key] : null
    },
    setItem: (key: string, value: string) => {
      if (broken) throw new Error('storage is full')
      data[key] = value
    }
  }
}

const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
function use(storage: ReturnType<typeof fakeStorage> | undefined) {
  Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true, writable: true })
}

afterEach(() => {
  if (original) Object.defineProperty(globalThis, 'localStorage', original)
  else delete (globalThis as { localStorage?: unknown }).localStorage
})

describe('a choice kept between two visits', () => {
  const LAYOUTS = ['grid', 'list'] as const

  it('is the default until the person chooses, then the choice, in the next visit too', () => {
    const storage = fakeStorage()
    use(storage)
    expect(readChoice('layout', LAYOUTS, 'list')).toBe('list')
    saveChoice('layout', 'grid')
    expect(storage.data.layout).toBe('grid')
    expect(readChoice('layout', LAYOUTS, 'list')).toBe('grid')
  })

  it('falls back to the default for a value nobody offers (an old or edited one)', () => {
    use(fakeStorage({ layout: 'cards' }))
    expect(readChoice('layout', LAYOUTS, 'list')).toBe('list')
  })

  it('keeps one page\'s choice apart from another\'s', () => {
    use(fakeStorage({ 'plugins.layout': 'grid' }))
    expect(readChoice('plugins.layout', LAYOUTS, 'list')).toBe('grid')
    expect(readChoice('workflows.layout', LAYOUTS, 'list')).toBe('list')
  })

  it('does not fail when the storage refuses or is missing', () => {
    use(fakeStorage({}, true))
    expect(readChoice('layout', LAYOUTS, 'list')).toBe('list')
    expect(() => saveChoice('layout', 'grid')).not.toThrow()
    use(undefined)
    expect(readChoice('layout', LAYOUTS, 'list')).toBe('list')
    expect(() => saveChoice('layout', 'grid')).not.toThrow()
  })
})
