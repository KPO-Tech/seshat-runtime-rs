import { describe, expect, it } from 'vitest'
import { MAX_TURNS, MIN_TURNS, choiceValue, parseChoice, parseTurns } from './agentSettings'

describe('the agent page values', () => {
  it('writes a model as a select value and reads it back', () => {
    expect(choiceValue({ provider: 'setting-1', model: 'claude-x' })).toBe('setting-1::claude-x')
    expect(parseChoice('setting-1::claude-x')).toEqual({ provider: 'setting-1', model: 'claude-x' })
    // A model id may hold colons itself: only the first pair of them separates.
    expect(parseChoice('s::ollama:llama3:8b')).toEqual({ provider: 's', model: 'ollama:llama3:8b' })
  })

  it('has no model for nothing or for a broken value', () => {
    expect(choiceValue(null)).toBe('')
    expect(choiceValue(undefined)).toBe('')
    expect(choiceValue({ provider: '', model: 'x' })).toBe('')
    for (const value of ['', 'nothing', '::model', 'provider::']) expect(parseChoice(value)).toBeNull()
  })

  it('keeps the turn limit a whole number within bounds, and empty means the default', () => {
    expect(parseTurns('')).toBeNull()
    expect(parseTurns('  ')).toBeNull()
    expect(parseTurns('120')).toBe(120)
    expect(parseTurns('0')).toBe(MIN_TURNS)
    expect(parseTurns('99999')).toBe(MAX_TURNS)
    expect(parseTurns('12.5')).toBeNaN()
    expect(parseTurns('many')).toBeNaN()
  })
})
