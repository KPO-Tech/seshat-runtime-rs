import type { MailMessage } from './teamWork'

/** A step of a playbook (29.6a), as the host keeps it: a role's turn, or a gate where the person decides. */
export type PlaybookStep =
  | { id: string; kind: 'role'; role: string; instruction: string; once?: boolean }
  | { id: string; kind: 'gate'; question: string; back_to?: string | null; rounds?: number }

/** A playbook of a team, as `GET /teams/{team}/playbooks` gives it. */
export type Playbook = { id: string; name: string; description?: string; steps: PlaybookStep[] }

/** A run of a playbook, as `GET /teams/{team}/playbook-runs` gives it. */
export type PlaybookRun = {
  id: string
  team: string
  playbook: string
  request: string
  state: 'running' | 'waiting' | 'done' | 'failed' | 'stopped'
  waiting?: { step: string; question: string; uncertain: boolean }
  outputs: { step: string; round: number; text: string }[]
  note?: string
  started_at: number
  updated_at: number
}

/** The answers a waiting run takes: a gate's, or a step's that may already have run. */
export type RunAnswer = { answer: 'approve' } | { answer: 'reject'; feedback: string } | { answer: 'redo' } | { answer: 'skip' }

// Ids the host takes: lower case letters, digits, `-` and `_` (`plain` in `agent-playbooks`).
const PLAIN = /^[a-z0-9_-]+$/
/** The most steps and the longest text the host takes (`MAX_STEPS`, `MAX_TEXT`). */
export const MAX_STEPS = 20
export const MAX_TEXT = 2000

/** A plain id made from a name: what the person typed, lower cased, accents and other signs turned to `-`. */
export function plainId(name: string, taken: string[] = []): string {
  const base =
    name
      .normalize('NFD')
      .replace(/[̀-ͯ]/g, '')
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 40) || 'step'
  let id = base
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`
  return id
}

/** What keeps a playbook from being kept, in the person's words' order; empty when it can be. */
export function playbookProblems(playbook: Playbook, roleIds: string[]): string[] {
  const problems: string[] = []
  if (!playbook.name.trim()) problems.push('name')
  if (!PLAIN.test(playbook.id) || playbook.id.length > 64) problems.push('id')
  if (playbook.steps.length === 0) problems.push('noSteps')
  if (playbook.steps.length > MAX_STEPS) problems.push('tooManySteps')
  const ids = playbook.steps.map((step) => step.id)
  if (new Set(ids).size !== ids.length) problems.push('sameStep')
  playbook.steps.forEach((step, at) => {
    if (!PLAIN.test(step.id) || step.id.length > 64) problems.push('stepId')
    const text = step.kind === 'role' ? step.instruction : step.question
    if (!text.trim() || text.length > MAX_TEXT) problems.push('text')
    if (step.kind === 'role' && !roleIds.includes(step.role)) problems.push('role')
    // A gate sends the run back to an earlier step only.
    if (step.kind === 'gate' && step.back_to && !ids.slice(0, at).includes(step.back_to)) problems.push('backTo')
  })
  return [...new Set(problems)]
}

// How the host begins what it writes to the person about a run (`tell_person_of_run`).
const RUN_NOTICE = /^Playbook run `([^`]+)` \(/

/** The run a message of the journal is about: the host's message to the person about it. */
export function runOf(message: Pick<MailMessage, 'from' | 'to' | 'body'>, runs: PlaybookRun[]): PlaybookRun | null {
  if (message.from !== 'host' || message.to !== 'person') return null
  const found = RUN_NOTICE.exec(message.body)
  return found ? (runs.find((run) => run.id === found[1]) ?? null) : null
}

/** What a step is called in a run: its role's name, or the gate. */
export function stepLabel(playbook: Playbook | undefined, stepId: string, name: (role: string) => string): string {
  const step = playbook?.steps.find((candidate) => candidate.id === stepId)
  if (!step) return stepId
  if (step.kind === 'gate') return stepId
  // An id made from the role (`nia`, `nia-2`) says no more than the role's name.
  return new RegExp(`^${step.role}(-\\d+)?$`).test(stepId) ? name(step.role) : `${stepId} · ${name(step.role)}`
}
