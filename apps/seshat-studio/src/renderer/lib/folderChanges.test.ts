import { describe, expect, it } from 'vitest'
import { diffRows, hunks, lineMarks, linesOf, markedPaths, pathInFolder, pathOnDisk, wholeRows, withRemoved, type DiffRow, type PathChange } from './folderChanges'

const shown = (rows: DiffRow[]) => rows.map((row) => `${row.type === 'add' ? '+' : row.type === 'del' ? '-' : ' '}${row.oldLineNo ?? '.'},${row.newLineNo ?? '.'} ${row.text}`)

describe('the paths of a folder', () => {
  it('names a file from the folder, however it was written', () => {
    expect(pathInFolder('D:\\work', 'D:\\work\\src\\a.rs')).toBe('src/a.rs')
    expect(pathInFolder('D:\\work\\', 'd:/Work/src/a.rs')).toBe('src/a.rs')
    expect(pathInFolder('D:\\work', './src\\a.rs')).toBe('src/a.rs')
    expect(pathInFolder('/home/me/work', '/home/me/work/a')).toBe('a')
    expect(pathInFolder('/home/me/work', '/home/me/Work/a')).toBeNull()
  })

  it('has no name for what is outside the folder, or the folder itself', () => {
    for (const path of ['D:\\other\\a', 'D:\\workshop\\a', 'D:\\work', '../a', 'src/../../a', '', '.', 'D:\\work\\..\\a']) expect(pathInFolder('D:\\work', path), path).toBeNull()
  })

  it('writes a path as the tree writes its own, and leaves one outside as it is', () => {
    expect(pathOnDisk('D:\\work', 'src/a.rs')).toBe('D:\\work\\src\\a.rs')
    expect(pathOnDisk('D:\\work\\', 'd:/work/src/a.rs')).toBe('D:\\work\\src\\a.rs')
    expect(pathOnDisk('/work', 'src/a.rs')).toBe('/work/src/a.rs')
    expect(pathOnDisk('D:\\work', 'C:\\elsewhere\\a')).toBe('C:\\elsewhere\\a')
  })
})

const changes: PathChange[] = [
  { path: 'src/new/a.rs', kind: 'new' },
  { path: 'src/new/b.rs', kind: 'new' },
  { path: 'src/edited.rs', kind: 'modified' },
  { path: 'docs/gone.md', kind: 'removed' },
  { path: 'docs/old/also-gone.md', kind: 'removed' },
  { path: 'moved.txt', kind: 'renamed', from: 'was.txt' },
]

describe('the marks of the tree', () => {
  it('finds a file’s change, and tells a folder holding changes by their tone', () => {
    const marked = markedPaths('/work', changes)
    expect(marked.file('moved.txt')?.from).toBe('was.txt')
    expect(marked.file('src/kept.rs')).toBeUndefined()
    expect([marked.folder('src/new'), marked.folder('docs'), marked.folder('docs/old'), marked.folder('src')]).toEqual(['new', 'removed', 'removed', 'changed'])
    expect(marked.folder('other')).toBeUndefined()
    expect(marked.folder('moved.txt')).toBeUndefined()
  })

  it('does not tell capitals apart on Windows only', () => {
    expect(markedPaths('D:\\work', changes).file('SRC/Edited.rs')?.kind).toBe('modified')
    expect(markedPaths('D:\\work', changes).folder('SRC')).toBe('changed')
    expect(markedPaths('/work', changes).file('SRC/Edited.rs')).toBeUndefined()
  })

  it('keeps in the tree the files and folders that were removed', () => {
    const docs = withRemoved([{ name: 'kept.md', isDirectory: false }], 'docs', changes, '/work')
    expect(docs).toEqual([
      { name: 'old', isDirectory: true },
      { name: 'gone.md', isDirectory: false },
      { name: 'kept.md', isDirectory: false },
    ])
    expect(withRemoved([], 'docs/old', changes, '/work')).toEqual([{ name: 'also-gone.md', isDirectory: false }])
    expect(withRemoved([], '', changes, '/work')).toEqual([{ name: 'docs', isDirectory: true }])
    // What is on the disk is not named twice, and nothing else is added.
    expect(withRemoved([{ name: 'Docs', isDirectory: true }], '', changes, 'D:\\work')).toEqual([{ name: 'Docs', isDirectory: true }])
    expect(withRemoved([], 'src', changes, '/work')).toEqual([])
    expect(withRemoved([], 'doc', changes, '/work')).toEqual([])
  })
})

describe('the marks of a file', () => {
  it('takes the last new line as no line', () => {
    expect(linesOf('a\r\nb\n')).toEqual(['a', 'b'])
    expect(linesOf('a\n\n')).toEqual(['a', ''])
    expect(linesOf('')).toEqual([])
  })

  it('puts each mark beside its lines', () => {
    const marks = lineMarks([
      { kind: 'removed', line: 0, lines: 0 },
      { kind: 'replaced', line: 2, lines: 2 },
      { kind: 'added', line: 6, lines: 1 },
      { kind: 'removed', line: 8, lines: 0 },
    ])
    expect([...marks.bars]).toEqual([[2, 1], [3, 1], [6, 2]])
    expect([...marks.removed]).toEqual([[0, 0], [8, 3]])
  })

  it('rebuilds the difference from the file now and its marks', () => {
    // Before: one, two, three, four, five, six. After: zero removed nothing; two replaced, four taken out, a line added.
    const now = 'one\nTWO\n2bis\nthree\nfive\nsix\nseven\n'
    const rows = diffRows(now, [
      { kind: 'replaced', line: 2, lines: 2, before: 'two\n' },
      { kind: 'removed', line: 4, lines: 0, before: 'four\n' },
      { kind: 'added', line: 7, lines: 1 },
    ])
    expect(shown(rows)).toEqual([
      ' 1,1 one',
      '-2,. two',
      '+.,2 TWO',
      '+.,3 2bis',
      ' 3,4 three',
      '-4,. four',
      ' 5,5 five',
      ' 6,6 six',
      '+.,7 seven',
    ])
  })

  it('puts lines removed before the first one first', () => {
    expect(shown(diffRows('b\n', [{ kind: 'removed', line: 0, lines: 0, before: 'a\n' }]))).toEqual(['-1,. a', ' 2,1 b'])
    expect(shown(diffRows('', [{ kind: 'removed', line: 0, lines: 0, before: 'a\nb\n' }]))).toEqual(['-1,. a', '-2,. b'])
  })

  it('shows a whole file added or removed', () => {
    expect(shown(wholeRows('a\nb\n', 'add'))).toEqual(['+.,1 a', '+.,2 b'])
    expect(shown(wholeRows('a\n', 'del'))).toEqual(['-1,. a'])
  })

  it('keeps the changes with the lines around them', () => {
    const text = Array.from({ length: 20 }, (_, index) => `l${index + 1}`).join('\n')
    const rows = hunks(diffRows(text, [{ kind: 'added', line: 5, lines: 1 }, { kind: 'added', line: 15, lines: 1 }]), 1)
    expect(rows.map((row) => row.text)).toEqual(['⋯', 'l4', 'l5', 'l6', '⋯', 'l14', 'l15', 'l16', '⋯'])
    // Changes that are close are one part, and a file changed from its first line has no dots before it.
    expect(hunks(diffRows(text, [{ kind: 'added', line: 1, lines: 1 }, { kind: 'added', line: 3, lines: 1 }]), 1).map((row) => row.text)).toEqual(['l1', 'l2', 'l3', 'l4', '⋯'])
    expect(hunks(diffRows(text, []), 1)).toEqual([])
  })
})
