// The words that change between an old memory and the new one (14.18d2b): a longest common subsequence over words,
// enough for texts of 300 characters at most, so no library is needed.

/** A run of text, and whether it is not in the other text. */
export type DiffPart = { text: string; changed: boolean }

/** Words with the spaces after them, so the parts join back into the text. */
function words(text: string): string[] {
  return text.match(/\S+\s*/g) ?? []
}

/** The same word, without its trailing spaces or case. */
function same(a: string, b: string): boolean {
  return a.trim().toLowerCase() === b.trim().toLowerCase()
}

/** Joins neighbouring words of the same kind into one part. */
function merge(parts: DiffPart[]): DiffPart[] {
  const merged: DiffPart[] = []
  for (const part of parts) {
    const last = merged[merged.length - 1]
    if (last && last.changed === part.changed) last.text += part.text
    else merged.push({ ...part })
  }
  return merged
}

/** `before` and `after` cut into parts, those only in one of them marked changed. */
export function diffWords(before: string, after: string): { before: DiffPart[]; after: DiffPart[] } {
  const a = words(before)
  const b = words(after)
  // lengths[i][j]: the longest common run of a[i..] and b[j..].
  const lengths = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0))
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lengths[i][j] = same(a[i], b[j]) ? lengths[i + 1][j + 1] + 1 : Math.max(lengths[i + 1][j], lengths[i][j + 1])
    }
  }
  const left: DiffPart[] = []
  const right: DiffPart[] = []
  let i = 0
  let j = 0
  while (i < a.length && j < b.length) {
    if (same(a[i], b[j])) {
      left.push({ text: a[i++], changed: false })
      right.push({ text: b[j++], changed: false })
    } else if (lengths[i + 1][j] >= lengths[i][j + 1]) {
      left.push({ text: a[i++], changed: true })
    } else {
      right.push({ text: b[j++], changed: true })
    }
  }
  while (i < a.length) left.push({ text: a[i++], changed: true })
  while (j < b.length) right.push({ text: b[j++], changed: true })
  return { before: merge(left), after: merge(right) }
}

/** A line of a line diff: kept, added in the newer text, or removed from the older one. */
export type DiffLine = { text: string; kind: 'same' | 'added' | 'removed' }

/**
 * The lines of `after` against `before` (14.20a: a plan's versions), in reading order: a line only in `before` is
 * removed, one only in `after` is added. The same longest common subsequence as the word diff, over lines.
 */
export function diffLines(before: string, after: string): DiffLine[] {
  const a = before.split('\n')
  const b = after.split('\n')
  const lengths = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0))
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lengths[i][j] = a[i] === b[j] ? lengths[i + 1][j + 1] + 1 : Math.max(lengths[i + 1][j], lengths[i][j + 1])
    }
  }
  const lines: DiffLine[] = []
  let i = 0
  let j = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      lines.push({ text: a[i], kind: 'same' })
      i++
      j++
    } else if (lengths[i + 1][j] >= lengths[i][j + 1]) {
      lines.push({ text: a[i++], kind: 'removed' })
    } else {
      lines.push({ text: b[j++], kind: 'added' })
    }
  }
  while (i < a.length) lines.push({ text: a[i++], kind: 'removed' })
  while (j < b.length) lines.push({ text: b[j++], kind: 'added' })
  return lines
}
