// The files of a repository read on GitHub, as the tree of files asks for them: a folder at a time, a search over every
// path.
import type { FileSource } from '@renderer/components/files/fileSource'
import { readGitHub, type PathsAnswer, type TreeAnswer } from './githubRead'
import { matchPaths } from './panelView'

/** `onPartial` is told whether GitHub's list of paths was cut, so that a search says it could not look everywhere. */
export function githubFileSource(project: string, at: string, rootName: string, onPartial: (partial: boolean) => void): FileSource {
  // The whole list of paths is asked at the first search, and once.
  let paths: Promise<PathsAnswer> | null = null
  return {
    root: '',
    rootName,
    join: (parent, name) => (parent ? `${parent}/${name}` : name),
    list: async (path) => {
      const tree = await readGitHub<TreeAnswer>(project, { what: 'tree', path, at })
      return tree.entries.map((entry) => ({ name: entry.name, isDirectory: entry.type === 'dir' }))
    },
    search: async (text) => {
      paths ??= readGitHub<PathsAnswer>(project, { what: 'paths', at })
      const all = await paths.catch((error: unknown) => {
        paths = null
        throw error
      })
      onPartial(all.truncated)
      return matchPaths(all.paths, text).map((path) => ({ path, relativePath: path, name: path.slice(path.lastIndexOf('/') + 1), isDirectory: false }))
    },
  }
}
