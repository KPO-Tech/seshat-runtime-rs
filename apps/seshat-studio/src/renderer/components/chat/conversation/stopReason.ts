// Why a turn ended, when the person should be told: the host sends a `stop_reason` with every end of a turn, and a turn that ran into
// a limit looked exactly like one that was finished (the page ignored the word). Pure, so the rule is tested with no window.

/** The stop reasons of the host that are no ordinary end: the work may be unfinished. */
export const NOTABLE_STOPS = ['max_turns', 'token_budget', 'time_limit', 'max_tokens', 'refusal', 'halted'] as const
export type NotableStop = (typeof NOTABLE_STOPS)[number]

/** The reason to show for the end of a turn, or null for an ordinary end (`end_turn`), a stop the person asked for, or none given. */
export function notableStop(reason: string | null | undefined): NotableStop | null {
  return (NOTABLE_STOPS as readonly string[]).includes(reason ?? '') ? (reason as NotableStop) : null
}

/** Whether the notice offers to carry on: a refusal is the model's answer, and a hook that stopped the turn would stop it again. */
export function offersContinue(reason: NotableStop): boolean {
  return reason !== 'refusal' && reason !== 'halted'
}
