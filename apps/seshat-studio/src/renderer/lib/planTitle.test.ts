import { describe, expect, it } from 'vitest'
import { headingOf, humanizeSlug, planTitle } from './planTitle'

describe('planTitle', () => {
  it('prefers the first heading of the plan, with its accents', () => {
    expect(planTitle({ slug: 'etude-faisabilite-ia', content: '# Étude de faisabilité : IA agricole\n\n1. Cadrer' })).toBe('Étude de faisabilité : IA agricole')
  })

  it('falls back to the slug when the text has no heading first', () => {
    expect(planTitle({ slug: 'my-plan', content: '1. First\n# Later' })).toBe('My Plan')
    expect(planTitle({ slug: 'my-plan' })).toBe('My Plan')
  })

  it('drops the marks around a heading', () => {
    expect(headingOf('\n## **Plan** de travail ##\ntext')).toBe('Plan de travail')
    expect(humanizeSlug('a-b-c')).toBe('A B C')
  })
})
