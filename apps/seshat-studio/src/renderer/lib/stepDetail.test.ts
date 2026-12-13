import { describe, expect, it } from 'vitest'
import { stepDetail } from './stepDetail'

describe('stepDetail', () => {
  it('is standard until the person chooses', () => {
    expect(stepDetail(null)).toBe('standard')
    expect(stepDetail('detailed')).toBe('detailed')
    expect(stepDetail('compact')).toBe('compact')
  })
})
