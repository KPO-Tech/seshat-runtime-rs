import { describe, expect, it } from 'vitest'
import { parseBashResult } from './helpers'
import { shellCommand, shellLanguage } from './shellTools'

const parsed = (content: string) => parseBashResult({ content, isError: false })

describe("what the host's shells answer", () => {
  it('is told apart: how it ended, its output, its errors, what was refused', () => {
    expect(parsed('exit code 0\nline one\nline two')).toMatchObject({ exitCode: 0, stdout: 'line one\nline two', stderr: null })
    expect(parsed('exit code 1\nsome\n[stderr]\nbad thing\nworse')).toMatchObject({ exitCode: 1, stdout: 'some', stderr: 'bad thing\nworse' })
    expect(parsed('exit code 2\n[stderr]\nonly errors')).toMatchObject({ exitCode: 2, stdout: '', stderr: 'only errors' })
    expect(parsed('exit code 0\n(no output)')).toMatchObject({ exitCode: 0, stdout: '', stderr: null })
    expect(parsed('exit code 0\nok\n[refused by the sandbox] commands cannot write D:\\x: no')).toMatchObject({
      stdout: 'ok',
      refused: ['commands cannot write D:\\x: no'],
    })
    expect(parsed('timed out after 120 s; the command and what it started were stopped\nsome')).toMatchObject({ exitCode: null, ended: 'timeout', stdout: 'some' })
    expect(parsed('ended by a signal\n(no output)')).toMatchObject({ ended: 'signal', stdout: '' })
  })

  it('leaves what is not one as it came', () => {
    expect(parsed('Denied (or not answered): the command did not run.')).toMatchObject({ exitCode: null, stdout: null, stderr: null })
    expect(parsed('started job_1 in the background')).toMatchObject({ stdout: null })
    // The former engine's form is still read.
    expect(parsed('Exit code: 3\nOutput:\nold\nErrors:\nworse')).toMatchObject({ exitCode: 3, stdout: 'old', stderr: 'worse' })
  })
})

describe('a shell call', () => {
  it('gives its command and the language of its colours', () => {
    expect(shellCommand({ command: 'ls' })).toBe('ls')
    expect(shellCommand({ script: 'ls -a', reason: 'x' })).toBe('ls -a')
    expect(shellLanguage({ name: 'bash', input: {} })).toBe('bash')
    expect(shellLanguage({ name: 'powershell', input: {} })).toBe('powershell')
    expect(shellLanguage({ name: 'run_outside_sandbox', input: { shell: 'powershell' } })).toBe('powershell')
  })
})
