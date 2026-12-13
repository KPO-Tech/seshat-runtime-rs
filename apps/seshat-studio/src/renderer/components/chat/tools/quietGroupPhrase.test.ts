import { describe, expect, it } from 'vitest'
import type { ToolUseBlock } from '@renderer/api/types'
import { summarizeTool } from './quietGroupPhrase'

const call = (name: string, rest: Partial<ToolUseBlock> = {}): ToolUseBlock => ({ type: 'tool_use', id: '1', name, input: { path: '/work/hooks/pre-commit' }, ...rest })
const done = { content: 'ok', isError: false }
const refused = { content: 'refused', isError: true }

describe('the line of a call that writes a file', () => {
  it.each(['write_file', 'write', 'write_xlsx', 'write_docx'])('%s says it wrote only once it has', (name) => {
    for (const _status of ['pending', 'running', 'awaiting_approval'] as const) {
      expect(summarizeTool(call(name, { _status })), _status).toBe('Writing pre-commit')
    }
    // A call with no state and no answer yet is running.
    expect(summarizeTool(call(name))).toBe('Writing pre-commit')
    expect(summarizeTool(call(name, { _status: 'completed', _result: done }))).toBe('Wrote pre-commit')
    // Read again from the conversation: the answer alone says how it ended.
    expect(summarizeTool(call(name, { _result: done }))).toBe('Wrote pre-commit')
    expect(summarizeTool(call(name, { _result: refused }))).toBe('Write pre-commit')
    expect(summarizeTool(call(name, { _status: 'failed' }))).toBe('Write pre-commit')
  })

  it('does the same for an edit, with the lines changed once done', () => {
    expect(summarizeTool(call('edit_file', { _status: 'running' }))).toBe('Editing pre-commit')
    expect(summarizeTool(call('edit_file', { _result: { ...done, metadata: { lines_added: 2, lines_removed: 1 } } }))).toBe('Edited pre-commit +2 -1')
    expect(summarizeTool(call('edit_file', { _result: refused }))).toBe('Edit pre-commit')
  })

  it('does not say a file was written while its name is still being given', () => {
    const unnamed = call('write_file', { input: {}, _status: 'pending' })
    expect(summarizeTool(unnamed)).toBe('Writing a file')
    expect(summarizeTool({ ...unnamed, _status: 'completed' })).toBe('Wrote a file')
    expect(summarizeTool({ ...unnamed, _status: 'failed' })).toBe('Write a file')
    expect(summarizeTool(call('edit_file', { input: {}, _status: 'running' }))).toBe('Editing a file')
  })
})

describe('the other lines', () => {
  it('are as before', () => {
    expect(summarizeTool(call('read_file', { _status: 'running' }))).toBe('Read pre-commit')
    expect(summarizeTool(call('bash', { input: {} }))).toBe('Ran a command')
  })
})
