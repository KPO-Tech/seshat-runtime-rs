import { describe, expect, it } from 'vitest'
import { matching, stepped } from './choices'

const CHOICES = ['main', 'dev', 'feat/14.20e-studio-workflows', 'docs/14.15-plan'].map((name) => ({ id: name, label: name }))
const names = (typed: string) => matching(CHOICES, typed).map((choice) => choice.id)

describe('a list to choose from', () => {
  it('shows every choice until something is typed', () => {
    expect(names('')).toEqual(['main', 'dev', 'feat/14.20e-studio-workflows', 'docs/14.15-plan'])
    expect(names('   ')).toHaveLength(4)
  })

  it('keeps those holding every word typed, whatever the case, in their order', () => {
    expect(names('14')).toEqual(['feat/14.20e-studio-workflows', 'docs/14.15-plan'])
    expect(names('PLAN docs')).toEqual(['docs/14.15-plan'])
    expect(names('studio plan')).toEqual([])
  })

  it('goes round the ends with the arrows', () => {
    expect(stepped(0, 1, 3)).toBe(1)
    expect(stepped(2, 1, 3)).toBe(0)
    expect(stepped(0, -1, 3)).toBe(2)
    expect(stepped(0, 1, 0)).toBe(0)
  })
})
