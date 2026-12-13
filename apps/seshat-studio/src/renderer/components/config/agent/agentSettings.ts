import type { ModelRef } from '@renderer/api/types'

// What the agent page of Settings does with its three values, as pure functions so that it is tested with no window.

/** The fewest and the most model calls a turn may be given (the host keeps the same bounds). */
export const MIN_TURNS = 1
export const MAX_TURNS = 1000

/** The value a select holds for a model: the provider and the model joined, or '' for none. */
export function choiceValue(ref: ModelRef | null | undefined): string {
  return ref && ref.provider && ref.model ? `${ref.provider}::${ref.model}` : ''
}

/** The model a select value names, or null for none (an empty or a broken value). */
export function parseChoice(value: string): ModelRef | null {
  const at = value.indexOf('::')
  if (at <= 0 || at === value.length - 2) return null
  return { provider: value.slice(0, at), model: value.slice(at + 2) }
}

/** The turn limit a text field gives: a whole number within bounds, or null (empty: the default); NaN for text that is no number. */
export function parseTurns(text: string): number | null {
  const trimmed = text.trim()
  if (trimmed === '') return null
  if (!/^\d+$/.test(trimmed)) return Number.NaN
  return Math.min(MAX_TURNS, Math.max(MIN_TURNS, Number(trimmed)))
}
