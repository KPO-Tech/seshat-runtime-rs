import { describe, expect, it } from 'vitest'
import { allMidnight, dayOnly, CELL_ROWS, CHUNK, cellText, columnKind, isNumber, nextShown } from './tableChunks'

describe('tableChunks', () => {
  it('adds a chunk at a time and never goes past the total', () => {
    expect(nextShown(CHUNK, 10_000)).toBe(2 * CHUNK)
    expect(nextShown(CHUNK, CHUNK + 5)).toBe(CHUNK + 5)
    expect(nextShown(50, 50)).toBe(50)
  })
  it('writes a cell as text, nothing for a missing value', () => {
    expect([cellText(null), cellText(undefined), cellText(12.5), cellText('a'), cellText(false), cellText({ a: 1 })]).toEqual(['', '', '12.5', 'a', 'false', '{"a":1}'])
  })
  it('knows the numeric column types', () => {
    expect(['BIGINT', 'DOUBLE', 'DECIMAL(10,2)', 'INTEGER', 'VARCHAR', 'DATE'].map(isNumber)).toEqual([true, true, true, true, false, false])
  })
  it('tells the kind of a column from its type, for the header icon', () => {
    expect(['BIGINT', 'DECIMAL(10,2)', 'DATE', 'TIMESTAMP', 'TIMESTAMP WITH TIME ZONE', 'BOOLEAN', 'VARCHAR', 'WHATEVER'].map(columnKind)).toEqual(['number', 'number', 'date', 'date', 'date', 'boolean', 'text', 'text'])
  })
  it('shows a few rows in the conversation', () => {
    expect(CELL_ROWS).toBeLessThanOrEqual(10)
  })
  it('leaves out the hour of a date column only when it is midnight everywhere', () => {
    expect(allMidnight(['2026-01-11T00:00:00', '2026-06-28T00:00:00', null])).toBe(true)
    expect(allMidnight(['2026-01-11T00:00:00', '2026-06-28T08:30:00'])).toBe(false)
    expect(allMidnight([])).toBe(false)
    expect(dayOnly('2026-01-11T00:00:00')).toBe('2026-01-11')
    expect(dayOnly(null)).toBe('')
  })
})
