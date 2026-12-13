import { describe, expect, it } from 'vitest'
import type { StreamingBlock } from '@renderer/stores/session'
import { markPromptAnswered, withoutAnsweredPrompts } from './answeredPrompts'

describe('a question the person answered', () => {
  it('does not come back with the next copy of the stream', () => {
    const asking = (id: string): StreamingBlock => ({
      type: 'tool_use',
      index: 0,
      id,
      name: 'ask_user_question',
      input: {},
      _prompt: { promptId: id, type: 'choice', message: 'May it?', options: [] },
    })
    const blocks = [asking('answered'), asking('waiting')]
    expect(withoutAnsweredPrompts(blocks)).toBe(blocks)

    markPromptAnswered('answered')
    const shown = withoutAnsweredPrompts(blocks)
    expect(shown[0]).toMatchObject({ id: 'answered', _prompt: undefined })
    expect(shown[1]).toBe(blocks[1])
  })

  it('gives its place to the next of those asked with it', () => {
    const question = (promptId: string) => ({ promptId, type: 'choice' as const, message: promptId, options: [] })
    const blocks: StreamingBlock[] = [
      {
        type: 'tool_use',
        index: 0,
        id: 'call',
        name: 'ask_user_question',
        input: {},
        _prompt: question('r.0'),
        _later: [question('r.1'), question('r.2')],
      },
    ]
    markPromptAnswered('r.0')
    const second = withoutAnsweredPrompts(blocks)
    expect(second[0]).toMatchObject({ _prompt: { promptId: 'r.1' }, _later: [{ promptId: 'r.2' }] })
    markPromptAnswered('r.1')
    markPromptAnswered('r.2')
    // The stream's older copy, which still holds the first, comes to the same.
    expect(withoutAnsweredPrompts(blocks)[0]).toMatchObject({ _prompt: undefined, _later: undefined })
  })
})
