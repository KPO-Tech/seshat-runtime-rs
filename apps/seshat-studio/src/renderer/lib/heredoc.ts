// A shell command may hand a whole program to an interpreter between two markers (`python - <<'EOF'` … `EOF`). The
// shell's colours show that body as one long string: it is cut out here, to be coloured as the language it is in.

export type CodePart = { language: string; code: string }

const INTERPRETERS: Array<[RegExp, string]> = [
  [/\bpython[0-9.]*\b/, 'python'],
  [/\b(?:node|deno|bun)\b/, 'javascript'],
  [/\bruby\b/, 'ruby'],
  [/\bphp\b/, 'php'],
  [/\bperl\b/, 'perl'],
  [/\b(?:psql|sqlite3|mysql)\b/, 'sql'],
]

// `<<EOF`, `<<-EOF`, `<<'EOF'`, `<<"EOF"`; not a here-string (`<<<`).
const OPENING = /(?<!<)<<(-?)[ \t]*(["']?)([A-Za-z_][A-Za-z0-9_]*)\2/

/**
 * `code`, a command of `language`, in the pieces to colour: the command itself, and the body of each here-document given
 * to an interpreter that is known. The pieces joined by line breaks are the command.
 */
export function codeParts(code: string, language: string): CodePart[] {
  if (language !== 'bash') return [{ language, code }]
  const lines = code.split('\n')
  const parts: CodePart[] = []
  let from = 0
  for (let index = 0; index < lines.length; index += 1) {
    const opening = OPENING.exec(lines[index])
    if (!opening) continue
    const [, dash, , marker] = opening
    const end = lines.findIndex((line, at) => at > index && (dash ? line.replace(/^\t+/, '') : line) === marker)
    if (end === -1) continue
    const inside = INTERPRETERS.find(([name]) => name.test(lines[index]))?.[1]
    if (inside && end > index + 1) {
      parts.push({ language, code: lines.slice(from, index + 1).join('\n') })
      parts.push({ language: inside, code: lines.slice(index + 1, end).join('\n') })
      from = end
    }
    // Whatever the body holds is not read as the shell's: the search goes on after it.
    index = end
  }
  parts.push({ language, code: lines.slice(from).join('\n') })
  return parts
}
