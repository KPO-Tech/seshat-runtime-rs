import { beforeEach, describe, expect, it, vi } from 'vitest'
import { githubFileSource } from './githubFileSource'
import { readGitHub } from './githubRead'

vi.mock('./githubRead', () => ({ readGitHub: vi.fn() }))
const read = vi.mocked(readGitHub)

describe('the files of a repository, for the tree', () => {
  beforeEach(() => {
    read.mockReset()
  })

  it('lists a folder at the branch, a submodule being no folder to open', async () => {
    read.mockResolvedValue({ path: 'a', entries: [{ name: 'b', type: 'dir' }, { name: 'c.rs', type: 'file' }, { name: 'd', type: 'submodule' }] })
    const source = githubFileSource('p', 'dev', 'r', () => {})
    expect(source.root).toBe('')
    expect(source.rootName).toBe('r')
    expect(await source.list('a')).toEqual([{ name: 'b', isDirectory: true }, { name: 'c.rs', isDirectory: false }, { name: 'd', isDirectory: false }])
    expect(read).toHaveBeenCalledWith('p', { what: 'tree', path: 'a', at: 'dev' })
    expect(source.join('', 'a')).toBe('a')
    expect(source.join('a', 'b')).toBe('a/b')
  })

  it('searches every path, asked once, and says when the list was cut', async () => {
    read.mockResolvedValue({ paths: ['src/main.rs', 'docs/main.md', 'README.md'], truncated: true })
    const partial = vi.fn()
    const source = githubFileSource('p', 'dev', 'r', partial)
    expect(await source.search!('main src')).toEqual([{ path: 'src/main.rs', relativePath: 'src/main.rs', name: 'main.rs', isDirectory: false }])
    await source.search!('readme')
    expect(read).toHaveBeenCalledTimes(1)
    expect(partial).toHaveBeenLastCalledWith(true)
  })

  it('asks again after a search that failed', async () => {
    read.mockRejectedValueOnce(new Error('offline')).mockResolvedValue({ paths: ['a'], truncated: false })
    const source = githubFileSource('p', 'dev', 'r', () => {})
    await expect(source.search!('a')).rejects.toThrow('offline')
    expect(await source.search!('a')).toHaveLength(1)
  })
})
