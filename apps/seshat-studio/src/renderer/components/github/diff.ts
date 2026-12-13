// A file's patch as GitHub gives it (unified), read into lines, and paired for a side-by-side view.

export type DiffLine = {
  kind: 'hunk' | 'add' | 'del' | 'same' | 'note'
  /** The line's number before the change, and after it. */
  before?: number
  after?: number
  text: string
}

const HUNK = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/

export function parsePatch(patch: string): DiffLine[] {
  const lines: DiffLine[] = []
  let before = 0
  let after = 0
  const raw = patch.split('\n')
  if (raw.at(-1) === '') raw.pop()
  for (const line of raw) {
    const hunk = HUNK.exec(line)
    if (hunk) {
      before = Number(hunk[1])
      after = Number(hunk[2])
      lines.push({ kind: 'hunk', text: line })
    } else if (line.startsWith('+')) {
      lines.push({ kind: 'add', after: after++, text: line.slice(1) })
    } else if (line.startsWith('-')) {
      lines.push({ kind: 'del', before: before++, text: line.slice(1) })
    } else if (line.startsWith('\\')) {
      lines.push({ kind: 'note', text: line.slice(1).trim() })
    } else {
      lines.push({ kind: 'same', before: before++, after: after++, text: line.slice(1) })
    }
  }
  return lines
}

export type SideRow =
  | { kind: 'hunk' | 'note'; text: string }
  | { kind: 'pair'; left?: DiffLine; right?: DiffLine }

/** The lines side by side: what was removed faces what was added in its place, in order. */
export function sideBySide(lines: DiffLine[]): SideRow[] {
  const rows: SideRow[] = []
  let removed: DiffLine[] = []
  let added: DiffLine[] = []
  const flush = () => {
    for (let i = 0; i < Math.max(removed.length, added.length); i++) rows.push({ kind: 'pair', left: removed[i], right: added[i] })
    removed = []
    added = []
  }
  for (const line of lines) {
    if (line.kind === 'del') {
      if (added.length) flush()
      removed.push(line)
    } else if (line.kind === 'add') {
      added.push(line)
    } else {
      flush()
      if (line.kind === 'same') rows.push({ kind: 'pair', left: line, right: line })
      else rows.push({ kind: line.kind, text: line.text })
    }
  }
  flush()
  return rows
}
