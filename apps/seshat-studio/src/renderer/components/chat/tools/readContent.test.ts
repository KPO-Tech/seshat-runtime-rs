import { describe, expect, it } from 'vitest'
import { parseReadToolContent } from './helpers'

describe('parseReadToolContent', () => {
  it('reads the numbered lines of the host back as the text and its first line', () => {
    expect(parseReadToolContent('     1\tfn main() {\n     2\t\n     3\t}')).toEqual({ text: 'fn main() {\n\n}', startLine: 1 })
  })

  it('leaves out the header and the note on the part read', () => {
    const part = '[read as windows-1252]\n    40\ta\tb\n    41\t\n[lines 40-41 of 90; read on with offset 42]'
    expect(parseReadToolContent(part)).toEqual({ text: 'a\tb\n', startLine: 40 })
    expect(parseReadToolContent('     7\tx\n     8')).toEqual({ text: 'x\n', startLine: 7 })
  })

  it('shows as it is what is not numbered lines', () => {
    for (const text of ['(`a.txt` is empty)', 'plain words\n     2\tnot a file', '']) {
      expect(parseReadToolContent(text)).toEqual({ text })
    }
  })
})
