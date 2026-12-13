import { describe, expect, it } from 'vitest'
import type { Message } from '@renderer/api/types'
import { isInterruptedTurnNote } from './interruptedTurnNote'

const user = (text: string, id?: string): Message => ({ id, role: 'user', content: [{ type: 'text', text }] }) as Message

describe('the notes the host sends to the model, not drawn as the person\'s', () => {
  it('knows the note of an interrupted turn, and the notes that start like the host\'s', () => {
    expect(isInterruptedTurnNote(user('[The previous turn was interrupted by the user before it finished.]'))).toBe(true)
    expect(isInterruptedTurnNote(user('[From the host] You ended your turn, but your task list still has unfinished items:'))).toBe(true)
    expect(isInterruptedTurnNote(user('[From the host] Output token limit hit. Resume directly.'))).toBe(true)
    expect(isInterruptedTurnNote(user('anything', 'msg-interrupted-turn-3'))).toBe(true)
  })

  it('leaves what the person wrote, and the assistant\'s messages', () => {
    expect(isInterruptedTurnNote(user('Continue from where you stopped.'))).toBe(false)
    expect(isInterruptedTurnNote(user('Please explain [From the host] in the docs'))).toBe(false)
    expect(isInterruptedTurnNote({ role: 'assistant', content: [{ type: 'text', text: '[From the host] x' }] } as Message)).toBe(false)
  })
})
