// A permission the host asks the person for itself (places outside the working directory, a command let out of the
// sandbox, code run in the browser's server, a card of the project's board marked done, a milestone reached). It comes as
// a prompt with choices, and says what it is about in `metadata.authorization`; the page draws it as a permission, in its
// own words, and answers with a choice's label.

export type AskedPlace = { path: string; write: boolean }

export type Authorization =
  | { kind: 'places'; places: AskedPlace[]; reason: string | null; runsLater: boolean; shared: boolean }
  | { kind: 'outside_sandbox' | 'browser_code'; code: string; language: string; reason: string }
  | { kind: 'card_done' | 'milestone_reached'; title: string; reason: string }

/** One waiting for the person: what it is about, and what to answer for each of its buttons. */
export type PendingAuthorization = {
  promptId: string
  about: Authorization
  /** The label of the choice that allows it: once, or for this turn. */
  allow: string
  /** For the places only: the label of the choice that allows them for the conversation. */
  allowConversation?: string
  /** For the places only, when offered: the label of the choice that allows them for good ("Always for this folder"). */
  allowAlways?: string
  deny: string
}

type PromptRequest = {
  options?: Array<{ label?: unknown }>
  metadata?: Record<string, unknown>
}

/**
 * The permission `request` asks for, or null when it asks none this page knows how to draw: it is then shown as the
 * question it also is, so that it can still be answered. The host orders the choices: for places this turn, the
 * conversation, no; for code once, no; for a card yes, no.
 */
export function authorizationOf(request: PromptRequest): PendingAuthorization | null {
  const promptId = request.metadata?.prompt_id
  const about = aboutOf(request.metadata?.authorization)
  if (typeof promptId !== 'string' || !promptId || !about) return null
  const labels = (request.options ?? []).map((option) => option.label)
  if (!labels.every((label): label is string => typeof label === 'string' && label !== '')) return null
  if (about.kind === 'places') {
    // This turn, the conversation, [always for this folder,] no: "always" is not offered for a protected place.
    if (labels.length === 4) {
      return { promptId, about, allow: labels[0], allowConversation: labels[1], allowAlways: labels[2], deny: labels[3] }
    }
    if (labels.length !== 3) return null
    return { promptId, about, allow: labels[0], allowConversation: labels[1], deny: labels[2] }
  }
  if (labels.length !== 2) return null
  return { promptId, about, allow: labels[0], deny: labels[1] }
}

function aboutOf(raw: unknown): Authorization | null {
  if (!raw || typeof raw !== 'object') return null
  const said = raw as Record<string, unknown>
  if (said.kind === 'places') {
    const places = Array.isArray(said.places) ? said.places.map(placeOf) : []
    if (places.length === 0 || !places.every((place): place is AskedPlace => place !== null)) return null
    return {
      kind: 'places',
      places,
      reason: typeof said.reason === 'string' && said.reason ? said.reason : null,
      runsLater: said.runs_later === true,
      shared: said.shared === true,
    }
  }
  if (said.kind === 'card_done' || said.kind === 'milestone_reached') {
    const { kind, title, reason } = said
    if (typeof title !== 'string' || !title || typeof reason !== 'string') return null
    return { kind, title, reason }
  }
  if (said.kind === 'outside_sandbox' || said.kind === 'browser_code') {
    const { kind, code, language, reason } = said
    if (typeof code !== 'string' || !code || typeof reason !== 'string') return null
    return { kind, code, language: typeof language === 'string' && language ? language : 'bash', reason }
  }
  return null
}

function placeOf(raw: unknown): AskedPlace | null {
  const place = raw as { path?: unknown; write?: unknown } | null
  if (!place || typeof place.path !== 'string' || !place.path || typeof place.write !== 'boolean') return null
  return { path: place.path, write: place.write }
}
