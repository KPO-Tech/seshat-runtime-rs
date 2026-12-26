import { beforeEach, describe, expect, it, vi } from 'vitest'

const kept = new Map<string, string>()
vi.stubGlobal('localStorage', {
  getItem: (key: string) => kept.get(key) ?? null,
  setItem: (key: string, value: string) => void kept.set(key, value),
})

// A new start of the app: the store is read again from what was kept.
async function start() {
  vi.resetModules()
  return (await import('./outputsCard')).useOutputsCard
}

describe('the Results card', () => {
  beforeEach(() => kept.clear())

  it('is closed until the person opens it, then stays as they left it', async () => {
    const first = await start()
    expect(first.getState().open).toBe(false)
    first.getState().setOpen(true)
    expect((await start()).getState().open).toBe(true)
    ;(await start()).getState().setOpen(false)
    expect((await start()).getState().open).toBe(false)
  })
})
