import { describe, expect, it } from 'vitest'
import { plainQuestion, questionParts } from './questionText'

describe('the code a question holds', () => {
  it('is told apart from its text', () => {
    const question = 'Run this once:\n\n```bash\ncargo test\necho done\n```\n\nReason: **it** must.'
    expect(questionParts(question)).toEqual([
      { kind: 'text', text: 'Run this once:' },
      { kind: 'code', language: 'bash', code: 'cargo test\necho done' },
      { kind: 'text', text: 'Reason: **it** must.' },
    ])
    expect(plainQuestion(question)).toBe('Run this once: cargo test echo done Reason: **it** must.')
  })

  it('ends only at a fence as long as the one that opened it', () => {
    const parts = questionParts('````bash\necho "```"\n```\nrm x\n````\nafter')
    expect(parts).toEqual([
      { kind: 'code', language: 'bash', code: 'echo "```"\n```\nrm x' },
      { kind: 'text', text: 'after' },
    ])
  })

  it('is plain text when there is none, or when a fence never closes', () => {
    expect(questionParts('Which name?')).toEqual([{ kind: 'text', text: 'Which name?' }])
    expect(questionParts('a\n```bash\nb')).toEqual([{ kind: 'text', text: 'a\n```bash\nb' }])
  })
})
