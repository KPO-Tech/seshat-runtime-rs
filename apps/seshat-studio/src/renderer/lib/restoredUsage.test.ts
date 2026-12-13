import { describe, expect, it } from 'vitest'
import { restoredUsageFromSession } from './restoredUsage'

describe('the figures a session is given back on load', () => {
  it('reads the ones the host kept with the session (14.9d4k)', () => {
    expect(
      restoredUsageFromSession({
        total_turns: 3,
        usage: {
          input_tokens: 1200,
          output_tokens: 300,
          context_tokens: 1500,
          context_window: 200_000,
          context_compact_at: 160_000
        }
      })
    ).toEqual({
      turnNumber: 3,
      inputTokens: 1200,
      outputTokens: 300,
      context: { used: 1500, window: 200_000, compactAt: 160_000 }
    })
  })

  it('leaves the gauge out when no window was kept', () => {
    expect(
      restoredUsageFromSession({
        total_turns: 1,
        usage: {
          input_tokens: 40,
          output_tokens: 8,
          context_tokens: 48,
          context_window: 0,
          context_compact_at: 0
        }
      })
    ).toEqual({ turnNumber: 1, inputTokens: 40, outputTokens: 8 })
  })

  it('has nothing to draw for a session no turn has reported on', () => {
    expect(restoredUsageFromSession({ total_turns: 0 })).toBeNull()
    expect(restoredUsageFromSession({ total_turns: 2, usage: null })).toBeNull()
  })
})
