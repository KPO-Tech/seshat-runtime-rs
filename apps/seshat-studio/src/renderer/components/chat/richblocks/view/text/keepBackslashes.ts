/**
 * A component's text as Markdown should read it so that a backslash stays one (14.17a). In Markdown `\.` is an escaped
 * dot, so a Windows path such as `%USERPROFILE%\.cargo` lost its backslash; the text of a component is already a string
 * of the seshat-ui block, whose own escapes were read, so every backslash left is meant as written. It is doubled for
 * Markdown, except where Markdown keeps it anyway or needs it as written: code spans, code blocks and formulas (`$...$`
 * and `$$...$$`, whose LaTeX needs its backslashes). The person's own messages go through it too: what they typed is
 * shown as they typed it.
 */
export function keepBackslashes(text: string): string {
  if (!text.includes('\\')) return text
  let out = ''
  let i = 0
  while (i < text.length) {
    const c = text[i]
    // A run of backticks opens a code span or block, closed by the same run.
    if (c === '`') {
      const run = /^`+/.exec(text.slice(i))![0]
      const end = text.indexOf(run, i + run.length)
      if (end === -1) {
        out += text.slice(i)
        break
      }
      out += text.slice(i, end + run.length)
      i = end + run.length
      continue
    }
    // A formula: $$...$$ or $...$ on one line, closed before the text ends.
    if (c === '$') {
      const fence = text.startsWith('$$', i) ? '$$' : '$'
      const end = text.indexOf(fence, i + fence.length)
      const inside = end === -1 ? '' : text.slice(i + fence.length, end)
      if (end !== -1 && (fence === '$$' || (!inside.includes('\n') && inside.trim() !== ''))) {
        out += text.slice(i, end + fence.length)
        i = end + fence.length
        continue
      }
    }
    out += c === '\\' ? '\\\\' : c
    i++
  }
  return out
}
