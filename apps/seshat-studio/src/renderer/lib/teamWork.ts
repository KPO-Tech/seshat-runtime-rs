import type { Role } from '@renderer/lib/roles'

/** A message of a team's mailbox, as `GET /teams/{team}/mailbox` gives it. `from` is a role's id, `person` or `host`. */
export type MailMessage = {
  id: string
  from: string
  to: 'team' | 'person' | { roles: string[] }
  kind: string
  body: string
  at: number
}

/** A call a woken role was refused until the person allows it (29.4), as `GET /teams/{team}/asks` gives it. */
export type TeamAsk = {
  id: string
  role: string
  tool: string
  state: 'waiting' | 'approved' | 'refused' | 'used'
}

/**
 * The ask a message of the journal is about: the host's message to the person that names it (`ask \`id\``). Nothing for any
 * other message, so that no agent can put buttons in the journal by naming an ask.
 */
export function askOf(message: Pick<MailMessage, 'from' | 'to' | 'body'>, asks: TeamAsk[]): TeamAsk | null {
  if (message.from !== 'host' || message.to !== 'person') return null
  return asks.find((ask) => message.body.includes(`(ask \`${ask.id}\`)`)) ?? null
}

// How the host begins a woken role's questions to the person (`woken_questions`).
const ASKS_YOU = /^`([^`]+)` asks you, in a turn no one watched/

/**
 * The member whose questions a message of the journal passes on: the host's message to the person, naming a member of
 * `roleIds`. Nothing for any other message.
 */
export function questionFrom(message: Pick<MailMessage, 'from' | 'to' | 'body'>, roleIds: string[]): string | null {
  if (message.from !== 'host' || message.to !== 'person') return null
  const found = ASKS_YOU.exec(message.body)
  return found && roleIds.includes(found[1]) ? found[1] : null
}

/** A meeting of the team (29.5), as `GET /teams/{team}/meetings` gives it. */
export type Meeting = {
  id: string
  title: string
  agenda: string
  moderator: string
  participants: string[]
  turn_limit: number
  state: 'open' | 'closed'
  created_by: string
  created_at: number
  contributions: { role: string; text: string; at: number }[]
  minutes?: string
  decision?: string
  closed_by?: string
  closed_at?: number
}

// How the host begins its report of a closed meeting to the person (`report_to_person`).
const MEETING_CLOSED = /^Meeting `([^`]+)` \(.*\) was closed by `/

/** The meeting a message of the journal reports: the host's report to the person of a closed meeting. */
export function meetingOf(message: Pick<MailMessage, 'from' | 'to' | 'body'>, meetings: Meeting[]): Meeting | null {
  if (message.from !== 'host' || message.to !== 'person') return null
  const found = MEETING_CLOSED.exec(message.body)
  return found ? (meetings.find((meeting) => meeting.id === found[1]) ?? null) : null
}

/** Everyone a meeting speaks with: the moderator first, then the invited, each once. */
export function meetingPeople(meeting: Pick<Meeting, 'moderator' | 'participants'>): string[] {
  return [meeting.moderator, ...meeting.participants.filter((role) => role !== meeting.moderator)]
}

/** A wake-up of a role that waits or runs, as `GET /wakeups` gives it. */
export type Wakeup = {
  team: string
  role: string
  running: boolean
  attempts: number
  last_error: string | null
}

export type MemberState = { state: 'working' | 'queued' | 'retrying'; error?: string }

/** What each member of the team `teamId` is doing; a member with no wake-up is not listed. */
export function memberStates(wakeups: Wakeup[], teamId: string): Map<string, MemberState> {
  const states = new Map<string, MemberState>()
  for (const wake of wakeups) {
    if (wake.team !== teamId) continue
    if (wake.running) states.set(wake.role, { state: 'working' })
    else if (wake.last_error) states.set(wake.role, { state: 'retrying', error: wake.last_error })
    else states.set(wake.role, { state: 'queued' })
  }
  return states
}

/** What marks the conversation a team's work hangs from. */
export const teamSource = (teamId: string) => `team:${teamId}`

type SessionSummary = { session_id: string; source?: string; project_id?: string; created_at: number }

/**
 * The conversation of the team in its project, the oldest when there are several. One left in another project (the team
 * moved) is not taken: the host would refuse the roles there.
 */
export function teamConversation(sessions: SessionSummary[], teamId: string, projectId: string): string | null {
  const found = sessions
    .filter((session) => session.source === teamSource(teamId) && session.project_id === projectId)
    .sort((a, b) => a.created_at - b.created_at)
  return found[0]?.session_id ?? null
}

/** A role's session under a conversation, as `GET /sessions/{id}/roles` gives it. */
export type RoleSessionCard = { session_id: string; team: string; role: string }

/** The session of the member `roleId` of `teamId` among those of a conversation; none while it was never woken. */
export function roleSession(cards: RoleSessionCard[], teamId: string, roleId: string): string | null {
  return cards.find((card) => card.team === teamId && card.role === roleId)?.session_id ?? null
}

// How the host begins the text it wakes a role with (`mailbox_wake_material`). Were it worded otherwise, the text would
// only be shown whole.
const WOKEN = /^You were woken because (\d+) message\(s\) wait for you in your team's mailbox\./

/** The number of messages a wake-up brought, when `message` is the text the host woke a role with. */
export function wokenBy(message: { role: string; content: { type: string; text?: string }[] }): number | null {
  const first = message.content[0]
  if (message.role !== 'user' || first?.type !== 'text') return null
  const found = WOKEN.exec(first.text ?? '')
  return found ? Number(found[1]) : null
}

/** The member a new message goes to when the person chose none: the first that is on and reports to no one. */
export function firstHead(roles: Pick<Role, 'id' | 'reports_to' | 'enabled'>[]): string | null {
  const on = roles.filter((role) => role.enabled)
  return (on.find((role) => !role.reports_to) ?? on[0])?.id ?? null
}
