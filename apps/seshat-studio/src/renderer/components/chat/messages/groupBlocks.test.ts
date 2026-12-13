import { describe, expect, it } from 'vitest'
import type { ToolUseBlock } from '@renderer/api/types'
import { groupBlocks } from './runGrouping'

const call = (name: string, id: string): ToolUseBlock => ({ type: 'tool_use', id, name, input: {}, _status: 'completed' }) as unknown as ToolUseBlock
const thought = { type: 'thinking', thinking: 'hm' } as never
const kinds = (blocks: unknown[]) => groupBlocks(blocks as never, 'm').map((item) => item.kind)

describe('groupBlocks', () => {
  it('puts the web calls, the thoughts between them and the agents of one stretch in one run', () => {
    const blocks = [call('web_search', 'a'), thought, call('web_fetch', 'b'), call('wait_agent', 'c'), thought, call('agent', 'd'), call('bash', 'e')]
    expect(kinds(blocks)).toEqual(['quiet-group'])
  })

  it('keeps agents that have only agents beside them as a row of cards', () => {
    expect(kinds([call('agent', 'a'), call('agent', 'b')])).toEqual(['agent-group'])
  })

  it('takes agents into the run when other steps follow them', () => {
    expect(kinds([call('agent', 'a'), call('agent', 'b'), call('wait_agent', 'c'), call('web_fetch', 'd')])).toEqual(['quiet-group'])
  })

  it('takes a thought with nothing after it into the run, and leaves one before a word of the agent outside it', () => {
    const calls = [call('web_search', 'a'), call('web_fetch', 'b'), thought]
    const [run, ...rest] = groupBlocks(calls as never, 'm')
    expect(rest).toEqual([])
    expect(run.kind === 'quiet-group' && run.items.map((item) => item.kind)).toEqual(['tool', 'tool', 'thinking'])
    expect(kinds([...calls, { type: 'text', text: 'So.' }])).toEqual(['quiet-group', 'block', 'block'])
  })

  it('leaves a lone call as a block of its own', () => {
    expect(kinds([call('web_fetch', 'a')])).toEqual(['block'])
  })
})
