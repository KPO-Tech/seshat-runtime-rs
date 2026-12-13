import { describe, expect, it } from 'vitest'
import { codeParts } from './heredoc'

describe('a program handed to an interpreter inside a command', () => {
  it('is coloured as its own language, and the pieces are still the command', () => {
    const command = "cd app\npython3 - <<'EOF'\nimport json\nprint(1)\nEOF\nnode <<-JS > out\n\tconsole.log(1)\n\tJS\nls"
    const parts = codeParts(command, 'bash')
    expect(parts.map((part) => part.language)).toEqual(['bash', 'python', 'bash', 'javascript', 'bash'])
    expect(parts[1].code).toBe('import json\nprint(1)')
    expect(parts.map((part) => part.code).join('\n')).toBe(command)
  })

  it('leaves alone what is not one', () => {
    for (const command of [
      'ls -la',
      // Given to a program that reads text, not code.
      "cat > notes.txt <<'EOF'\npython is nice\nEOF",
      // Never closed, a here-string, and a marker inside another body.
      'python <<EOF\nprint(1)',
      'python <<< "print(1)"',
      "cat <<END\npython <<EOF\nx\nEOF\nEND",
    ]) {
      expect(codeParts(command, 'bash')).toEqual([{ language: 'bash', code: command }])
    }
    expect(codeParts('python <<EOF\nx\nEOF', 'powershell')).toHaveLength(1)
  })
})
