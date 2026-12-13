import { describe, expect, it } from 'vitest'
import { diffLines, editedChange, replacementsOf, writtenChange } from './lineDiff'

const shown = (before: string, after: string) => diffLines(before, after).map((row) => `${row.type === 'add' ? '+' : row.type === 'del' ? '-' : ' '}${row.oldLineNo ?? '.'},${row.newLineNo ?? '.'} ${row.text}`)

describe('the replacements of an edit', () => {
  it('reads one, or several', () => {
    expect(replacementsOf({ old_string: 'a', new_string: 'b' })).toEqual([{ before: 'a', after: 'b' }])
    expect(replacementsOf({ edits: [{ old_string: 'a', new_string: 'b' }, { old_string: 'c' }, null, { old_string: 'd', new_string: '' }] })).toEqual([{ before: 'a', after: 'b' }, { before: 'd', after: '' }])
    expect(replacementsOf({ content: 'x' })).toEqual([])
  })
})

describe('the difference of two texts', () => {
  it('keeps the lines they share', () => {
    expect(shown('a\nb\nc', 'a\nB\nc\nd')).toEqual([' 1,1 a', '-2,. b', '+.,2 B', ' 3,3 c', '+.,4 d'])
    expect(shown('a\nb', 'b')).toEqual(['-1,. a', ' 2,1 b'])
  })
})

describe('what a file tool did', () => {
  it('knows a file written for the first time from its answer, and counts its lines', () => {
    expect(writtenChange({ content: 'a\nb\n' }, 'created `n.txt` (4 bytes)')).toEqual({ created: true, linesAdded: 2, linesRemoved: 0 })
    expect(writtenChange({ content: 'c\n', append: true }, 'appended to `n.txt` (6 bytes)')).toEqual({ created: false, linesAdded: 1, linesRemoved: 0 })
    expect(writtenChange({ content: 'a\nb\n', append: true }, 'created `n.txt` (4 bytes)')).toEqual({ created: true, linesAdded: 2, linesRemoved: 0 })
    // What a replaced file held is not known: nothing is counted.
    expect(writtenChange({ content: 'a\nb\n' }, 'replaced `n.txt` (4 bytes)')).toEqual({ created: false, linesAdded: 0, linesRemoved: 0 })
  })

  it('counts the lines an edit changed, in every place it changed them', () => {
    expect(editedChange({ old_string: 'a\nb\nc', new_string: 'a\nB\nB2\nc' }, 'edited `x`: 1 place changed\nfrom line 3')).toEqual({ created: false, linesAdded: 2, linesRemoved: 1 })
    expect(editedChange({ old_string: 'x', new_string: 'y', replace_all: true }, 'edited `x`: 3 places changed\nfrom line 1, 3 occurrences')).toEqual({ created: false, linesAdded: 3, linesRemoved: 3 })
    const several = { edits: [{ old_string: 'a', new_string: 'b' }, { old_string: 'c', new_string: 'c\nd' }] }
    expect(editedChange(several, 'edited `x`: 3 places changed\nedit 1: from line 1, 2 occurrences\nedit 2: from line 9')).toEqual({ created: false, linesAdded: 3, linesRemoved: 2 })
  })
})
