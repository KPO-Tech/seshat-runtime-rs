import { describe, expect, it } from 'vitest'
import type { StreamingBlock } from './sessionTypes'
import { streamingToContentBlocks } from './streamingContent'

// What a finished streamed answer becomes in the transcript (see streamingToContentBlocks): the blocks the page drew, turned
// into the shape a message keeps. The copies matter - the next turn's stream keeps writing to the ones it was given.

describe('streamingToContentBlocks', () => {
  it('keeps the text and the thinking of an answer, in their order', () => {
    const blocks: StreamingBlock[] = [
      { type: 'thinking', index: 0, thinking: 'weighing it' },
      { type: 'text', index: 1, text: 'Here is the answer.' },
    ]
    expect(streamingToContentBlocks(blocks)).toEqual([
      { type: 'thinking', thinking: 'weighing it' },
      { type: 'text', text: 'Here is the answer.' },
    ])
  })

  it('carries a tool call with what it was given and what it ended as', () => {
    const blocks: StreamingBlock[] = [
      {
        type: 'tool_use',
        index: 0,
        id: 't1',
        name: 'run_checks',
        input: { only: ['test'] },
        metadata: { tool_input: { only: ['test'] } },
        _status: 'completed',
        _partialInput: '{"only":["test"]}',
        _result: { content: 'passed', isError: false, durationMs: 900, metadata: { exit_code: 0 } },
        _approval: { toolUseId: 't1', toolName: 'run_checks', toolInput: { only: ['test'] } },
        _prompt: { promptId: 'p1', type: 'confirm', message: 'Run them?', options: [{ label: 'Yes', value: true }] },
        _message: 'Running the checks',
      },
    ]
    expect(streamingToContentBlocks(blocks)[0]).toMatchObject({
      type: 'tool_use',
      id: 't1',
      name: 'run_checks',
      input: { only: ['test'] },
      _status: 'completed',
      _partialInput: '{"only":["test"]}',
      _result: { content: 'passed', isError: false, metadata: { exit_code: 0 } },
      _approval: { toolInput: { only: ['test'] } },
      _prompt: { promptId: 'p1', options: [{ label: 'Yes', value: true }] },
      _message: 'Running the checks',
    })
  })

  it('copies what it carries, so writing to the result never reaches the stream it came from', () => {
    const blocks: StreamingBlock[] = [
      { type: 'tool_use', index: 0, id: 't1', name: 'write_file', input: { path: 'a.ts' }, metadata: { tool_input: { path: 'a.ts' } } },
    ]
    const [converted] = streamingToContentBlocks(blocks)
    if (converted.type !== 'tool_use') throw new Error('expected the tool call back')

    ;(converted.input as Record<string, unknown>).path = 'b.ts'
    ;(converted.metadata as Record<string, unknown> | undefined)!.tool_input = { path: 'b.ts' }

    expect(blocks[0]).toMatchObject({ input: { path: 'a.ts' }, metadata: { tool_input: { path: 'a.ts' } } })
  })
})
