import { describe, expect, it } from 'vitest'
import type { ToolUseBlock } from '@renderer/api/types'
import { stepLine } from './stepLine'

const call = (name: string, input: Record<string, unknown>, status = 'completed') => ({
  kind: 'tool' as const,
  tool: { type: 'tool_use', id: 'a', name, input, _status: status } as unknown as ToolUseBlock
})

describe('stepLine', () => {
  it('says the call and what it is on: a file by its name, a command, a pattern', () => {
    expect(stepLine(call('read_file', { path: 'crates/seshat-host/src/host.rs' }))).toMatchObject({ label: 'Read', detail: 'host.rs' })
    expect(stepLine(call('bash', { command: 'git log\n  --oneline' }))).toMatchObject({ label: 'Bash', detail: 'git log --oneline' })
    expect(stepLine(call('bash', { command: 'git log', description: 'Read the history' }))).toMatchObject({ detail: 'Read the history' })
    expect(stepLine(call('grep', { pattern: 'fn main', path: '' }))).toMatchObject({ label: 'Grep', detail: 'fn main' })
    expect(stepLine(call('git_status', {}))).toMatchObject({ detail: '' })
  })

  it('says whether the call is still running', () => {
    expect(stepLine(call('bash', {}, 'running'))).toMatchObject({ running: true })
    expect(stepLine(call('bash', {}, 'failed'))).toMatchObject({ running: false })
  })

  it('shows the start of a thought on one line', () => {
    expect(stepLine({ kind: 'thinking', thinkingId: 't', thinking: 'The tests\n\nare named well.' })).toEqual({
      kind: 'thinking',
      detail: 'The tests are named well.'
    })
  })
})
