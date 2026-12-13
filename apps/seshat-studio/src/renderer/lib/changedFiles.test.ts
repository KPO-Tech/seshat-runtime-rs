import { describe, expect, it } from 'vitest'
import { callFiles, collectChangedFiles } from './changedFiles'

let next = 0
const call = (name: string, input: Record<string, unknown>, metadata?: Record<string, unknown>, isError = false) => ({ type: 'tool_use', id: `c${next++}`, name, input, _result: { isError, metadata } })
const command = (files: Array<[string, string]>, isError = false) => call('bash', { command: 'x' }, { changed_files: files.map(([path, kind]) => ({ path, kind })) }, isError)
const turn = (...content: ReturnType<typeof call>[]) => collectChangedFiles([{ role: 'assistant', content }]).map((file) => `${file.status} ${file.path}`)

describe('the files a call changed', () => {
  it('reads what the result says, and nothing that is not a file', () => {
    expect(callFiles({ changed_files: [{ path: 'a', kind: 'new' }, { path: '', kind: 'new' }, { path: 'b', kind: 'other' }, null, { kind: 'new' }] })).toEqual([{ path: 'a', kind: 'new' }])
    expect(callFiles({ changed_files: 'a' })).toEqual([])
    expect(callFiles(undefined)).toEqual([])
  })
})

describe('the files changed during a turn', () => {
  it('lists what commands created, changed and removed, a failed command included', () => {
    expect(turn(command([['made', 'new'], ['changed', 'modified'], ['gone', 'removed']]), command([['half', 'new']], true))).toEqual(['created made', 'modified changed', 'deleted gone', 'created half'])
  })

  it('says of a file what the whole turn did to it', () => {
    expect(turn(command([['a', 'new']]), command([['a', 'modified']]))).toEqual(['created a'])
    expect(turn(command([['a', 'new'], ['b', 'modified']]), command([['a', 'removed'], ['b', 'removed']]))).toEqual(['deleted b'])
    expect(turn(command([['a', 'removed']]), command([['a', 'new']]))).toEqual(['modified a'])
  })

  it('names a file once, whether a file tool or a command touched it', () => {
    expect(turn(call('write_file', { path: 'D:\\work\\src\\a.rs' }), command([['src/a.rs', 'modified']]))).toEqual(['modified D:\\work\\src\\a.rs'])
    expect(turn(command([['src/a.rs', 'new']]), call('edit_file', { path: './src/a.rs' }))).toEqual(['created src/a.rs'])
    // Two files of one name in two folders stay two.
    expect(turn(command([['a.rs', 'new']]), call('edit_file', { path: 'src/a.rs' }))).toEqual(['created a.rs', 'modified src/a.rs'])
  })

  it('says a file written for the first time is new, and counts what the file tools changed', () => {
    const answered = (name: string, input: Record<string, unknown>, content: string) => ({ ...call(name, input), _result: { isError: false, content } })
    const files = collectChangedFiles([{ role: 'assistant', content: [
      answered('write_file', { path: 'n.md', content: 'a\nb\n' }, 'created `n.md` (4 bytes)'),
      answered('edit_file', { path: 'n.md', old_string: 'b', new_string: 'B\nc' }, 'edited `n.md`: 1 place changed\nfrom line 2'),
      answered('write_file', { path: 'old.md', content: 'x\n' }, 'replaced `old.md` (2 bytes)'),
    ] }])
    expect(files.map((file) => [file.path, file.status, file.linesAdded, file.linesRemoved])).toEqual([['n.md', 'created', 4, 1], ['old.md', 'modified', 0, 0]])
  })

  it('takes nothing from a file tool that failed or a call that is running', () => {
    expect(turn(call('write_file', { path: 'a' }, undefined, true))).toEqual([])
    expect(collectChangedFiles([{ role: 'assistant', content: [{ type: 'tool_use', id: 'r', name: 'write_file', input: { path: 'a' } } as never] }])).toEqual([])
  })
})
