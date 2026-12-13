import { describe, expect, it } from 'vitest'
import { toolFilePath } from './toolFilePath'
import { collectChangedFiles } from './changedFiles'

describe('toolFilePath', () => {
  it('reads the name the host gives the file, and the former one', () => {
    expect(toolFilePath({ path: 'src/main.rs' })).toBe('src/main.rs')
    expect(toolFilePath({ file_path: 'src/old.rs' })).toBe('src/old.rs')
    expect(toolFilePath({ path: '', file_path: 'src/old.rs' })).toBe('src/old.rs')
    expect(toolFilePath({ pattern: 'x' })).toBe('')
    expect(toolFilePath(undefined)).toBe('')
  })

  it('lists the files the host wrote and edited in a turn', () => {
    const call = (id: string, name: string, path: string) => ({ type: 'tool_use', id, name, input: { path }, _result: { isError: false } })
    const files = collectChangedFiles([{ role: 'assistant', content: [call('a', 'write_file', 'docs/a.md'), call('b', 'edit_file', 'src/b.rs')] }])
    expect(files.map((file) => [file.name, file.path])).toEqual([['a.md', 'docs/a.md'], ['b.rs', 'src/b.rs']])
  })
})
