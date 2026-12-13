import type { Session } from '@renderer/api/types'

/** The context figure the runtime last reported in the session's last turn. */
export type RestoredContext = { used: number; window: number; compactAt: number }

type RestoredUsage = {
  turnNumber: number
  inputTokens: number
  outputTokens: number
  /** What the composer's gauge draws when the app starts again, until a turn reports its own figure. */
  context?: RestoredContext
}

type StoredUsage = NonNullable<Session['usage']>

// The host keeps the turn count on the session, and since 14.9d4k the figures of its last turn beside it. The overview's
// statistics and the context gauge are therefore rebuilt after a restart from the stored session instead of starting empty.
export function restoredUsageFromSession(detail: {
  total_turns?: number
  usage?: StoredUsage | null
}): RestoredUsage | null {
  const stored = detail.usage
  if (!stored) return null
  return {
    turnNumber: detail.total_turns ?? 0,
    inputTokens: stored.input_tokens,
    outputTokens: stored.output_tokens,
    ...(stored.context_window > 0 && stored.context_tokens > 0
      ? {
          context: {
            used: stored.context_tokens,
            window: stored.context_window,
            compactAt: stored.context_compact_at
          }
        }
      : {})
  }
}
