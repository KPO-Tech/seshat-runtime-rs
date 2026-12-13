// A question may hold code between fences, as in Markdown: the command a card asks about. Only the fences are read: the
// rest stays the plain text it is, so nothing else a question says is drawn as anything but itself.

export type QuestionPart = { kind: 'text'; text: string } | { kind: 'code'; language: string; code: string }

const OPENING = /^(`{3,})[ \t]*([A-Za-z0-9_+-]*)[ \t]*$/

/** The text and the code of a question, in order. A fence that never closes is text. */
export function questionParts(question: string): QuestionPart[] {
  const lines = question.split('\n')
  const parts: QuestionPart[] = []
  let text: string[] = []
  const flush = () => {
    const joined = text.join('\n').replace(/^\n+|\n+$/g, '')
    if (joined) parts.push({ kind: 'text', text: joined })
    text = []
  }
  for (let index = 0; index < lines.length; index += 1) {
    const opening = OPENING.exec(lines[index])
    if (opening) {
      // The closing fence is backticks alone, at least as many: a shorter run inside the code is part of it.
      const closes = (line: string) => /^`+[ \t]*$/.test(line) && line.trim().length >= opening[1].length
      const end = lines.findIndex((line, at) => at > index && closes(line))
      if (end !== -1) {
        flush()
        parts.push({ kind: 'code', language: opening[2] || 'text', code: lines.slice(index + 1, end).join('\n') })
        index = end
        continue
      }
    }
    text.push(lines[index])
  }
  flush()
  return parts
}

/** A question on one line, for a row that names it: its fences gone, its code kept. */
export function plainQuestion(question: string): string {
  return questionParts(question)
    .map((part) => (part.kind === 'text' ? part.text : part.code))
    .join(' ')
    .replace(/\s+/g, ' ')
    .trim()
}
