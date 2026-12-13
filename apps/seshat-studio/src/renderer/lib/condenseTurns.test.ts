import { describe, expect, it } from 'vitest'
import { condenseByDefault } from './condenseTurns'

describe('condenseByDefault', () => {
  it('is on in the Home chat and off in a project', () => {
    expect(condenseByDefault(undefined)).toBe(true)
    expect(condenseByDefault('')).toBe(true)
    expect(condenseByDefault('D:/work/app')).toBe(false)
  })
})
