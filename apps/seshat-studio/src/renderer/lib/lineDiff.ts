// What a file tool changed, from what the call asked and what it answered: the host sends the page no more than that.
import type { DiffRow } from './folderChanges'
import { linesOf } from './folderChanges'

export type Replacement = { before: string; after: string }

/** The replacements an `edit_file` call asked for: one (`old_string`, `new_string`), or several (`edits`). */
export function replacementsOf(input: Record<string, unknown>): Replacement[] {
  const one = (value: unknown): Replacement[] => {
    const edit = value as { old_string?: unknown; new_string?: unknown } | null
    return typeof edit?.old_string === 'string' && typeof edit.new_string === 'string' ? [{ before: edit.old_string, after: edit.new_string }] : []
  }
  return Array.isArray(input.edits) ? input.edits.flatMap(one) : one(input)
}

/** The difference of two texts line by line (the longest run of lines they share is kept). */
export function diffLines(before: string, after: string): DiffRow[] {
  const old = before.split('\n')
  const now = after.split('\n')
  const n = old.length
  const m = now.length
  const shared: number[][] = Array.from({ length: n + 1 }, () => Array.from({ length: m + 1 }, () => 0))
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) shared[i][j] = old[i] === now[j] ? shared[i + 1][j + 1] + 1 : Math.max(shared[i + 1][j], shared[i][j + 1])
  }
  const rows: DiffRow[] = []
  let i = 0
  let j = 0
  while (i < n || j < m) {
    if (i < n && j < m && old[i] === now[j]) {
      rows.push({ type: 'context', oldLineNo: i + 1, newLineNo: j + 1, text: old[i] })
      i++
      j++
    } else if (i < n && (j >= m || shared[i + 1][j] >= shared[i][j + 1])) {
      rows.push({ type: 'del', oldLineNo: i + 1, newLineNo: null, text: old[i] })
      i++
    } else {
      rows.push({ type: 'add', oldLineNo: null, newLineNo: j + 1, text: now[j] })
      j++
    }
  }
  return rows
}

export type FileToolChange = {
  /** The call made the file. */
  created: boolean
  linesAdded: number
  linesRemoved: number
}

/** What a `write_file` call that succeeded did, `answer` being what it said: `created`, `replaced` or `appended to`.
 *  A file replaced whole is counted for nothing: what it held is not known. */
export function writtenChange(input: Record<string, unknown>, answer: string): FileToolChange {
  const created = answer.startsWith('created ')
  const added = (created || input.append === true) && typeof input.content === 'string' ? linesOf(input.content).length : 0
  return { created, linesAdded: added, linesRemoved: 0 }
}

/** What an `edit_file` call that succeeded did, its answer saying how many places each replacement changed. */
export function editedChange(input: Record<string, unknown>, answer: string): FileToolChange {
  // After the first line, one line for each replacement: "from line 3, 2 occurrences".
  const places = answer.split('\n').slice(1)
  let linesAdded = 0
  let linesRemoved = 0
  replacementsOf(input).forEach((replacement, index) => {
    const times = Number(/, (\d+) occurrences/.exec(places[index] ?? '')?.[1] ?? 1)
    for (const row of diffLines(replacement.before, replacement.after)) {
      if (row.type === 'add') linesAdded += times
      else if (row.type === 'del') linesRemoved += times
    }
  })
  return { created: false, linesAdded, linesRemoved }
}
