import { describe, expect, it, vi } from 'vitest'
import type { ContentBlock, StreamEvent } from '@renderer/api/types'
import type { StreamingBlock } from '@renderer/components/chat/state/sessionTypes'

// The reducer of a streamed answer. It imports the page's store for the sub-agent half of the file; the reducer itself is a
// pure function of (blocks, event), so the store is stubbed and never called here.
vi.mock('@renderer/stores/session', () => ({ useSessionStore: { getState: () => ({}) } }))

import { reduceStreamChunk } from './streamReducers'

const start = (block: ContentBlock): StreamEvent => ({ type: 'content_block_start', content_block: block })

type DeltaChange = { delta?: string; delta_type?: 'text_delta' | 'thinking_delta' | 'input_json_delta'; partial_json?: string }

const delta = (change: DeltaChange): StreamEvent => ({ type: 'content_block_delta', ...change })

function textOf(blocks: StreamingBlock[]): string {
  const last = blocks[blocks.length - 1]
  return last?.type === 'text' ? last.text : ''
}

describe('reduceStreamChunk', () => {
  it('does nothing for the events that carry no block', () => {
    for (const event of [
      { type: 'message_delta', stop_reason: 'end_turn' },
      { type: 'content_block_stop' },
      { type: 'message_stop' },
      { type: 'error', error: { message: 'boom' } },
    ] as StreamEvent[]) {
      expect(reduceStreamChunk([], event)).toBeNull()
    }
  })

  it('appends a text block at the index it will keep', () => {
    expect(reduceStreamChunk([], start({ type: 'text', text: '' }))).toEqual([{ type: 'text', index: 0, text: '' }])
  })

  it('appends a tool call as pending, with an empty partial input to fill', () => {
    const blocks = reduceStreamChunk([], start({ type: 'tool_use', id: 't1', name: 'run_checks', input: { only: ['test'] } }))
    expect(blocks).toHaveLength(1)
    expect(blocks?.[0]).toMatchObject({
      type: 'tool_use',
      index: 0,
      id: 't1',
      name: 'run_checks',
      input: { only: ['test'] },
      _status: 'pending',
      _partialInput: '',
    })
  })

  it('leaves a tool result out: the call it answers is already in the transcript', () => {
    expect(reduceStreamChunk([], start({ type: 'tool_result', tool_use_id: 't1', content: 'done' }))).toBeNull()
  })

  it('adds a text delta to the block being written, without changing the array it was given', () => {
    const first = reduceStreamChunk([], start({ type: 'text', text: '' })) ?? []
    const second = reduceStreamChunk(first, delta({ delta_type: 'text_delta', delta: 'Hello' })) ?? []
    expect(textOf(second)).toBe('Hello')

    const third = reduceStreamChunk(second, delta({ delta_type: 'text_delta', delta: ' there' })) ?? []
    expect(textOf(third)).toBe('Hello there')
    // What the presenter was drawing from is not written over: the reducers always return new blocks.
    expect(textOf(second)).toBe('Hello')
    expect(first[0]).not.toBe(third[0])
  })

  it('opens a thinking block of its own when a thought arrives after the text', () => {
    const text = reduceStreamChunk([], start({ type: 'text', text: 'Answer' })) ?? []
    const thinking = reduceStreamChunk(text, delta({ delta_type: 'thinking_delta', delta: 'Hmm' })) ?? []
    expect(thinking).toHaveLength(2)
    expect(thinking[1]).toEqual({ type: 'thinking', index: 1, thinking: 'Hmm' })
  })

  it('starts a text block on a delta that no block can take', () => {
    expect(reduceStreamChunk([], delta({ delta_type: 'text_delta', delta: 'First' }))).toEqual([
      { type: 'text', index: 0, text: 'First' },
    ])
  })

  it('builds a tool call’s input as its JSON arrives, ignoring a fragment that does not parse yet', () => {
    let blocks = reduceStreamChunk([], start({ type: 'tool_use', id: 't1', name: 'write_file', input: {} })) ?? []
    blocks = reduceStreamChunk(blocks, delta({ delta_type: 'input_json_delta', partial_json: '{"path":' })) ?? []
    expect(blocks[0]).toMatchObject({ _partialInput: '{"path":', input: {} })

    blocks = reduceStreamChunk(blocks, delta({ delta_type: 'input_json_delta', partial_json: ' "a.ts"}' })) ?? []
    expect(blocks[0]).toMatchObject({ _partialInput: '{"path": "a.ts"}', input: { path: 'a.ts' } })
  })
})
