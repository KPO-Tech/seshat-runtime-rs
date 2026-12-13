// A call of the board's tools (26.3, 26.6), as the conversation shows it: what it did, to which card or milestone, in
// which column. Read from the call's arguments and the host's answer (`crates/seshat-host/src/board_tools.rs`), which is
// all a conversation read again still has.

import { COLUMNS, type Column } from './board'

const VERBS = {
  board_read: 'read',
  board_add_card: 'add',
  board_update_card: 'update',
  board_move_card: 'move',
  board_add_milestone: 'addMilestone',
  board_update_milestone: 'updateMilestone',
  board_set_brief: 'setBrief',
} as const

export type BoardVerb = (typeof VERBS)[keyof typeof VERBS]

export function isBoardTool(name: string): name is keyof typeof VERBS {
  return Object.hasOwn(VERBS, name)
}

export type ListedCard = { id: string; title: string; link?: string; milestone?: string; start?: string }
export type ListedColumn = { column: Column; cards: ListedCard[] }
export type ListedMilestone = { id: string; title: string; done: number; all: number; reached: boolean; start?: string; startsOn?: string; dueOn?: string }
export type Overview = { milestones: ListedMilestone[]; board: ListedColumn[] }

export type BoardCall = {
  verb: BoardVerb
  /** Under way, done, or not done (it failed). */
  state: 'doing' | 'done' | 'not'
  /** The title of the card or the milestone, empty when neither the arguments nor the answer give it. */
  title: string
  /** Where the card is once the call is done, or where it was asked to go. */
  column: Column | null
  /** A call that declares a milestone reached: the person's to say. */
  reaching: boolean
  /** The milestone is reached, as the answer says. */
  reached: boolean
  /** The whole board, for a reading of it that answered. */
  overview: Overview | null
}

type Call = {
  name: string
  input: Record<string, unknown>
  _status?: string
  _result?: { content?: string; isError?: boolean }
}

const column = (value: unknown): Column | null => COLUMNS.find((known) => known === value) ?? null
const words = (value: unknown): string => (typeof value === 'string' ? value : '')

/** The line of a card change: `Moved card <id> to <column>: <title>`. */
const CHANGE = /^(?:Added|Changed|Moved) card \S+ (?:to|in) (\w+): (.*)$/
/** The line of a milestone change: `Changed milestone <id> (reached): <title>`. */
const MILESTONE_SAID = /^(?:Added|Changed) milestone \S+( \(reached\))?: (.*)$/
const MILESTONES = /^milestones \(\d+\):$/
const HEADING = /^(\w+) \((\d+)\):?$/
const MILESTONE_LINE = /^- (\S+): (.*) - (\d+)\/(\d+) done(, reached)?(?:, from (\d{4}-\d{2}-\d{2}))?(?:, due (\d{4}-\d{2}-\d{2}))?$/
const LISTED = /^- (\S+): (.*?)(?: <(\S+)>)?(?: \[(milestone-\S+)\])?$/

/** The board as `board_read` writes it whole: its milestones, then its columns; nothing when the answer is not one. */
export function readOverview(content: string): Overview | null {
  const milestones: ListedMilestone[] = []
  const columns: ListedColumn[] = []
  let inMilestones = false
  for (const line of content.split('\n')) {
    if (MILESTONES.test(line)) {
      inMilestones = true
      continue
    }
    const heading = HEADING.exec(line)
    const known = heading && column(heading[1])
    if (known) {
      inMilestones = false
      columns.push({ column: known, cards: [] })
      continue
    }
    if (inMilestones) {
      const listed = MILESTONE_LINE.exec(line)
      if (listed) {
        milestones.push({ id: listed[1], title: listed[2], done: Number(listed[3]), all: Number(listed[4]), reached: listed[5] !== undefined, ...(listed[6] ? { startsOn: listed[6] } : {}), ...(listed[7] ? { dueOn: listed[7] } : {}) })
      } else if (line.startsWith('  ') && milestones.length > 0) {
        milestones[milestones.length - 1].start = line.slice(2)
      }
      continue
    }
    const held = columns.at(-1)
    if (!held) continue
    const listed = LISTED.exec(line)
    if (listed) {
      held.cards.push({ id: listed[1], title: listed[2], ...(listed[3] ? { link: listed[3] } : {}), ...(listed[4] ? { milestone: listed[4] } : {}) })
    } else if (line.startsWith('  ') && held.cards.length > 0) {
      held.cards[held.cards.length - 1].start = line.slice(2)
    }
  }
  return columns.length === COLUMNS.length ? { milestones, board: columns } : null
}

/** One card as `board_read` writes it whole: its column and its title, in the lines before its text. */
function readCard(content: string): { title: string; column: Column | null } {
  const head = content.split('\ntext:\n')[0]
  return { title: /^title: (.*)$/m.exec(head)?.[1] ?? '', column: column(/^column: (\w+)$/m.exec(head)?.[1]) }
}

export function boardCall(tool: Call): BoardCall {
  const verb: BoardVerb = isBoardTool(tool.name) ? VERBS[tool.name] : 'read'
  const failed = tool._status === 'failed' || tool._result?.isError === true
  const answered = tool._result !== undefined && !failed && (tool._status ?? 'completed') === 'completed'
  const aboutMilestone = verb === 'addMilestone' || verb === 'updateMilestone' || verb === 'setBrief'
  const call: BoardCall = {
    verb,
    state: failed ? 'not' : answered ? 'done' : 'doing',
    title: words(tool.input.title),
    column: aboutMilestone ? null : verb === 'add' ? (column(tool.input.column) ?? 'todo') : column(tool.input.column),
    reaching: verb === 'updateMilestone' && tool.input.reached === true,
    reached: false,
    overview: null,
  }
  if (!answered) return call
  const content = tool._result?.content ?? ''
  // The brief has no title: the row names the call and the opened view shows the text written.
  if (verb === 'setBrief') return call
  if (aboutMilestone) {
    const said = MILESTONE_SAID.exec(content)
    return said ? { ...call, title: said[2], reached: said[1] !== undefined } : call
  }
  if (verb !== 'read') {
    const said = CHANGE.exec(content)
    return said ? { ...call, title: said[2], column: column(said[1]) } : call
  }
  if (typeof tool.input.card === 'string') return { ...call, ...readCard(content) }
  return { ...call, overview: readOverview(content) }
}
