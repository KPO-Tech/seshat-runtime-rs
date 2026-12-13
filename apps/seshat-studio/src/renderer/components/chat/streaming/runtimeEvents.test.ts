import { describe, expect, it } from 'vitest'
import { useSessionStore } from '@renderer/stores/session'
import { markPromptAnswered } from './answeredPrompts'
import { handleRuntimeEvent } from './runtimeEvents'

// The end of a turn keeps the reason the host gave, and the next turn clears it: the page shows a notice for a limit.
function send(type: string, extra: Record<string, unknown> = {}) {
  handleRuntimeEvent('s1', { type, ...extra }, useSessionStore.getState(), () => {}, () => null, () => {}, () => {})
}

describe('the reason a turn ended', () => {
  it('is kept at the end of a turn and cleared when the next one starts', () => {
    const reason = () => useSessionStore.getState().getAgentState('s1').lastStopReason
    expect(reason()).toBeNull()
    send('turn.started', { turn_number: 1 })
    send('turn.completed', { turn_number: 1, stop_reason: 'max_turns' })
    expect(reason()).toBe('max_turns')
    send('turn.started', { turn_number: 2 })
    expect(reason()).toBeNull()
    send('turn.completed', { turn_number: 2, stop_reason: 'end_turn' })
    expect(reason()).toBe('end_turn')
    send('turn.completed', { turn_number: 3 })
    expect(reason()).toBeNull()
  })
})

describe('a question the host asks for another call', () => {
  it('has a block of its own, beside the one the agent asked', () => {
    const store = () => useSessionStore.getState()
    const prompt = (message: string, id: string) =>
      handleRuntimeEvent(
        's3',
        {
          type: 'prompt.request',
          prompt_request: { type: 'choice', message, options: [], metadata: { prompt_id: id, tool_name: 'ask_user_question' } },
        },
        store(),
        () => {},
        () => null,
        () => {},
        () => {},
      )
    const asked = { questions: [{ question: 'Which name?', options: [] }] }
    store().setStreaming('s3', [{ type: 'tool_use', index: 0, id: 'call-1', name: 'ask_user_question', input: asked }])
    const blocks = () => store().getStreaming('s3').filter((block) => block.type === 'tool_use')

    prompt('Which name?', 'p1')
    expect(blocks()).toHaveLength(1)
    expect(blocks()[0]._prompt?.promptId).toBe('p1')

    prompt('The agent asks for access outside the working directory', 'p2')
    expect(blocks()).toHaveLength(2)
    expect(blocks()[0]._prompt?.promptId).toBe('p1')
    expect(blocks()[1]._prompt?.promptId).toBe('p2')

    // The next one the host asks goes in the block made for the first, behind it while that one waits.
    prompt('And this other folder', 'p3')
    expect(blocks()).toHaveLength(2)
    expect(blocks()[1]._prompt?.promptId).toBe('p2')
    expect(blocks()[1]._later?.map((later) => later.promptId)).toEqual(['p3'])
  })

  it('keeps the first of questions asked together in its place, the others behind it', () => {
    const store = () => useSessionStore.getState()
    const asked = { questions: [{ question: 'Which name?', options: [] }, { question: 'Which format?', options: [] }] }
    store().setStreaming('s4', [{ type: 'tool_use', index: 0, id: 'call-2', name: 'ask_user_question', input: asked }])
    for (const [n, question] of asked.questions.entries()) {
      handleRuntimeEvent(
        's4',
        {
          type: 'prompt.request',
          prompt_request: { type: 'choice', message: question.question, options: [], metadata: { prompt_id: `group.${n}` } },
        },
        store(),
        () => {},
        () => null,
        () => {},
        () => {},
      )
    }
    const blocks = store().getStreaming('s4').filter((block) => block.type === 'tool_use')
    expect(blocks).toHaveLength(1)
    expect(blocks[0]._prompt?.promptId).toBe('group.0')
    expect(blocks[0]._later?.map((later) => later.promptId)).toEqual(['group.1'])
  })
})

describe('a model call that is made again', () => {
  it('drops what was streamed of it and shows a waiting line until the answer comes', () => {
    const store = () => useSessionStore.getState()
    store().setStreaming('s1', [{ type: 'text', index: 0, text: 'A half' }])
    expect(store().streamingBySession['s1']).toHaveLength(1)
    send('model.retrying', { attempt: 1, wait_secs: 2 })
    expect(store().getAgentState('s1').stage?.stage).toBe('retrying')
    expect(store().streamingBySession['s1'] ?? []).toHaveLength(0)
    send('model.retrying', { resumed: true })
    expect(store().getAgentState('s1').stage).toBeNull()
  })
})

describe('a turn that went over to the fallback model', () => {
  it('keeps the name of the model until the next turn starts, and drops what the failed call showed', () => {
    const store = () => useSessionStore.getState()
    store().setStreaming('s2', [{ type: 'text', index: 0, text: 'A half' }])
    handleRuntimeEvent('s2', { type: 'model.fallback', model: 'backup-model' }, store(), () => {}, () => null, () => {}, () => {})
    expect(store().getAgentState('s2').fellBackTo).toBe('backup-model')
    expect(store().streamingBySession['s2'] ?? []).toHaveLength(0)
    handleRuntimeEvent('s2', { type: 'turn.started', turn_number: 2 }, store(), () => {}, () => null, () => {}, () => {})
    expect(store().getAgentState('s2').fellBackTo).toBeNull()
  })
})

describe('a permission the host asks for', () => {
  const store = () => useSessionStore.getState()
  const ask = (session: string, id: string, authorization: unknown, labels = ['Run it once', 'Deny']) =>
    handleRuntimeEvent(
      session,
      {
        type: 'prompt.request',
        prompt_request: {
          type: 'choice',
          message: 'The agent asks',
          options: labels.map((label) => ({ label, value: label })),
          metadata: { prompt_id: id, tool_name: 'authorization', authorization },
        },
      },
      store(),
      () => {},
      () => null,
      () => {},
      () => {},
    )
  const command = { kind: 'outside_sandbox', code: 'ls', language: 'bash', reason: 'to look' }
  const waiting = (session: string) => store().getAgentState(session).authorizations.map((one) => one.promptId)

  it('waits beside the answer, in the order asked, and leaves no row in it', () => {
    ask('s5', 'p1', command)
    ask('s5', 'p2', command)
    // The same one told again is not waited for twice.
    ask('s5', 'p1', command)
    expect(waiting('s5')).toEqual(['p1', 'p2'])
    expect(store().getStreaming('s5')).toEqual([])
  })

  it('does not come back once answered', () => {
    markPromptAnswered('answered-1')
    ask('s6', 'answered-1', command)
    expect(waiting('s6')).toEqual([])
    expect(store().getStreaming('s6')).toEqual([])
  })

  it('goes with the turn that asked it', () => {
    for (const end of ['turn.completed', 'turn.failed']) {
      ask('s7', `p-${end}`, command)
      expect(waiting('s7')).toEqual([`p-${end}`])
      handleRuntimeEvent('s7', { type: end }, store(), () => {}, () => null, () => {}, () => {})
      expect(waiting('s7')).toEqual([])
    }
  })

  it('of a kind the page does not know is asked as a question', () => {
    ask('s8', 'p9', { kind: 'network' })
    expect(waiting('s8')).toEqual([])
    const [block] = store().getStreaming('s8')
    expect(block.type === 'tool_use' && [block.name, block._prompt?.promptId]).toEqual(['ask_user_question', 'p9'])
  })
})
