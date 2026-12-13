import { describe, expect, it } from 'vitest'
import { notableStop, offersContinue } from './stopReason'

describe('why a turn ended', () => {
  it('names the limits and the refusal, and nothing for an ordinary end', () => {
    for (const reason of ['max_turns', 'token_budget', 'time_limit', 'max_tokens', 'refusal', 'halted']) expect(notableStop(reason)).toBe(reason)
    for (const reason of ['end_turn', 'cancelled', 'error', '', undefined, null, 'something_new']) expect(notableStop(reason)).toBeNull()
  })

  it('offers to continue after a limit, not after a refusal', () => {
    expect(offersContinue('max_turns')).toBe(true)
    expect(offersContinue('max_tokens')).toBe(true)
    expect(offersContinue('refusal')).toBe(false)
    expect(offersContinue('halted')).toBe(false)
  })
})
