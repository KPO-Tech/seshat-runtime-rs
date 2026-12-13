// A conversation's folder as an editor shows it (25.2): what the host says changed since the last commit, turned into
// the colours of the tree, the marks beside a file's lines and the rows of its differences.

export type ChangeKind = 'new' | 'modified' | 'removed' | 'renamed'
export type PathChange = { path: string; kind: ChangeKind; from?: string }
export type RepositoryState = 'repository' | 'no_repository' | 'no_git'
/** The host's `POST /files/changes`: the paths are from the folder, with `/`. */
export type FolderChanges = { state: RepositoryState; files: PathChange[]; truncated: boolean }

export type MarkKind = 'added' | 'replaced' | 'removed'
/** `line` is the first line marked, from 1; for removed lines, the line they came after (0 before the first). */
export type LineMark = { kind: MarkKind; line: number; lines: number; before?: string }
/** The host's `POST /files/diff`. */
export type FileChanges = { kind?: ChangeKind; before?: string; marks: LineMark[]; binary: boolean; too_big: boolean }

// A folder of Windows, whose names do not tell capitals apart.
const windows = (root: string) => root.includes('\\') || /^[a-z]:/i.test(root)
const absolute = (path: string) => /^([a-z]:[\\/]|[\\/])/i.test(path)
const parts = (path: string) => path.split(/[\\/]+/).filter((part) => part !== '' && part !== '.')

/** `path` (as a tool or the tree names it) from the folder `root`, with `/`; null when it is outside it, or is it. */
export function pathInFolder(root: string, path: string): string | null {
  const whole = parts(path)
  if (!absolute(path)) return whole.includes('..') || whole.length === 0 ? null : whole.join('/')
  const base = parts(root)
  const same = (a: string, b: string) => (windows(root) ? a.toLowerCase() === b.toLowerCase() : a === b)
  if (whole.length <= base.length || !base.every((part, index) => same(part, whole[index]))) return null
  const rest = whole.slice(base.length)
  return rest.includes('..') ? null : rest.join('/')
}

/** The path of the computer for `path`, absolute or from `root`, written as the tree writes its own. */
export function pathOnDisk(root: string, path: string): string {
  const inside = pathInFolder(root, path)
  if (inside === null) return path
  const separator = root.includes('\\') ? '\\' : '/'
  return `${root.replace(/[\\/]+$/, '')}${separator}${inside.split('/').join(separator)}`
}

export type Tone = 'new' | 'changed' | 'removed'
export const TONE_OF: Record<ChangeKind, Tone> = { new: 'new', modified: 'changed', renamed: 'changed', removed: 'removed' }
export const LETTER_OF: Record<ChangeKind, string> = { new: 'N', modified: 'M', removed: 'D', renamed: 'R' }

export type Marked = {
  /** The change of a file, by its path from the folder. */
  file: (path: string) => PathChange | undefined
  /** The tone of a folder that holds changes: all new, all removed, else changed. */
  folder: (path: string) => Tone | undefined
}

/** The changes of a folder, found by path. */
export function markedPaths(root: string, changes: readonly PathChange[]): Marked {
  const key = (path: string) => (windows(root) ? path.toLowerCase() : path)
  const files = new Map<string, PathChange>()
  const folders = new Map<string, Tone>()
  for (const change of changes) {
    files.set(key(change.path), change)
    const tone = TONE_OF[change.kind]
    const way = change.path.split('/')
    for (let depth = 1; depth < way.length; depth++) {
      const folder = key(way.slice(0, depth).join('/'))
      const held = folders.get(folder)
      folders.set(folder, held === undefined || held === tone ? tone : 'changed')
    }
  }
  return { file: (path) => files.get(key(path)), folder: (path) => folders.get(key(path)) }
}

export type Entry = { name: string; isDirectory: boolean }

/** The entries of the folder `at` (from the root, empty for the root), with those the removed files leave: they are no
 *  longer on the disk, and the tree still names them. */
export function withRemoved(entries: readonly Entry[], at: string, changes: readonly PathChange[], root: string): Entry[] {
  const key = (name: string) => (windows(root) ? name.toLowerCase() : name)
  const present = new Set(entries.map((entry) => key(entry.name)))
  const prefix = at === '' ? '' : `${key(at)}/`
  const added: Entry[] = []
  for (const change of changes) {
    if (change.kind !== 'removed' || !key(change.path).startsWith(prefix)) continue
    const rest = change.path.slice(prefix.length).split('/')
    if (present.has(key(rest[0]))) continue
    present.add(key(rest[0]))
    added.push({ name: rest[0], isDirectory: rest.length > 1 })
  }
  if (added.length === 0) return [...entries]
  // Folders first, then by name, as the disk's entries come.
  return [...entries, ...added].sort((a, b) => Number(b.isDirectory) - Number(a.isDirectory) || a.name.toLowerCase().localeCompare(b.name.toLowerCase()))
}

/** The lines of a text: the new line that ends it is not one. */
export function linesOf(text: string): string[] {
  if (text === '') return []
  return text.replace(/\r?\n$/, '').split(/\r?\n/)
}

export type LineMarks = {
  /** The mark beside a line, from 1, of added or replaced lines. */
  bars: Map<number, number>
  /** The mark of lines removed after a line (0: before the first). */
  removed: Map<number, number>
}

/** Where each mark is drawn: the index of the mark by line. */
export function lineMarks(marks: readonly LineMark[]): LineMarks {
  const bars = new Map<number, number>()
  const removed = new Map<number, number>()
  marks.forEach((mark, index) => {
    if (mark.kind === 'removed') removed.set(mark.line, index)
    else for (let line = mark.line; line < mark.line + mark.lines; line++) bars.set(line, index)
  })
  return { bars, removed }
}

export type DiffRow = { type: 'context' | 'add' | 'del'; oldLineNo: number | null; newLineNo: number | null; text: string }

/** Every line of the file, those taken out in their place: the file now and its marks give the difference whole. */
export function diffRows(now: string, marks: readonly LineMark[]): DiffRow[] {
  const lines = linesOf(now)
  const rows: DiffRow[] = []
  let old = 1
  let next = 1
  const context = (to: number) => {
    for (; next < to && next <= lines.length; next++) rows.push({ type: 'context', oldLineNo: old++, newLineNo: next, text: lines[next - 1] })
  }
  for (const mark of marks) {
    context(mark.kind === 'removed' ? mark.line + 1 : mark.line)
    for (const text of linesOf(mark.before ?? '')) rows.push({ type: 'del', oldLineNo: old++, newLineNo: null, text })
    for (let line = 0; line < mark.lines && next <= lines.length; line++, next++) rows.push({ type: 'add', oldLineNo: null, newLineNo: next, text: lines[next - 1] })
  }
  context(lines.length + 1)
  return rows
}

/** A whole file added, or removed. */
export function wholeRows(text: string, type: 'add' | 'del'): DiffRow[] {
  return linesOf(text).map((line, index) => ({ type, oldLineNo: type === 'del' ? index + 1 : null, newLineNo: type === 'add' ? index + 1 : null, text: line }))
}

/** The changed rows with `around` lines on each side; a row of dots stands for what is left out between them. */
export function hunks(rows: readonly DiffRow[], around = 3): DiffRow[] {
  const kept = new Array<boolean>(rows.length).fill(false)
  rows.forEach((row, index) => {
    if (row.type === 'context') return
    for (let i = Math.max(0, index - around); i <= Math.min(rows.length - 1, index + around); i++) kept[i] = true
  })
  const shown: DiffRow[] = []
  let left = false
  rows.forEach((row, index) => {
    if (!kept[index]) {
      left = true
      return
    }
    if (left) shown.push({ type: 'context', oldLineNo: null, newLineNo: null, text: '⋯' })
    left = false
    shown.push(row)
  })
  if (left && shown.length > 0) shown.push({ type: 'context', oldLineNo: null, newLineNo: null, text: '⋯' })
  return shown
}
