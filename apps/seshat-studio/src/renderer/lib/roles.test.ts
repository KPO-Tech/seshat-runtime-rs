import { describe, expect, it } from 'vitest'
import { freeName, parseLimit, parseList, roleId } from './roles'

describe('parseList', () => {
  it('trims, drops blanks and repeats', () => {
    expect(parseList(' read_file, bash ,,read_file')).toEqual(['read_file', 'bash'])
    expect(parseList('')).toEqual([])
  })
})

describe('parseLimit', () => {
  it('keeps a whole number of at least 1 and nothing else', () => {
    expect(parseLimit('12')).toBe(12)
    expect(parseLimit('0')).toBeNull()
    expect(parseLimit('-3')).toBeNull()
    expect(parseLimit('')).toBeNull()
    expect(parseLimit('abc')).toBeNull()
  })
})

describe('roleId', () => {
  it('makes an id the host accepts from a name', () => {
    expect(roleId('Ada Lovelace', [])).toBe('ada-lovelace')
    expect(roleId('Zoé  !', [])).toBe('zoe')
    expect(roleId('???', [])).toBe('role')
  })
  it('goes on with a number when the id is taken', () => {
    expect(roleId('Ada', ['ada'])).toBe('ada-2')
    expect(roleId('Ada', ['ada', 'ada-2'])).toBe('ada-3')
  })
})

describe('freeName', () => {
  it('keeps a free name and numbers a taken one, whatever its case', () => {
    expect(freeName('CTO', [])).toBe('CTO')
    expect(freeName('CTO', ['cto'])).toBe('CTO 2')
    expect(freeName('CTO', ['CTO', 'cto 2'])).toBe('CTO 3')
  })
})
