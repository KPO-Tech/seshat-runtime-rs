// A project's board (26.2): the cards the host keeps, in four columns. The page shows a move at once and the host makes
// it: both place a card the same way, counted from the top of its column, the card itself not counted. Above the cards,
// the milestones (26.6): large steps that a card may work towards.

export const COLUMNS = ['todo', 'doing', 'checking', 'done'] as const

export type Column = (typeof COLUMNS)[number]

export type CardMove = { at: number; from?: Column; to: Column; by: 'person' | 'agent' }

export type Card = {
  id: string
  title: string
  text?: string
  column: Column
  link?: string
  /** The id of the milestone it works towards. */
  milestone?: string
  /** Who added it (26.12); none for a card written before this was kept. */
  created_by?: 'person' | 'agent'
  created_at: number
  updated_at: number
  moves: CardMove[]
}

export type Milestone = {
  id: string
  title: string
  text?: string
  /** When it was reached, in seconds since 1970. */
  reached_at?: number
  /** The day it begins and the day it is due, as `YYYY-MM-DD` (26.9). */
  starts_on?: string
  due_on?: string
  /** Who added it (26.12); none for a milestone written before this was kept. */
  created_by?: 'person' | 'agent'
  created_at: number
  updated_at: number
}

/** Whether an agent added a card or a milestone; a card from before `created_by` was kept is told by its first move. */
export function addedByAgent(item: Card | Milestone): boolean {
  if (item.created_by) return item.created_by === 'agent'
  const first = 'moves' in item ? item.moves[0] : undefined
  return first !== undefined && first.from === undefined && first.by === 'agent'
}

/** What a project is for (26.8): the host keeps one step back, so that what an agent wrote can be taken back. */
export type Brief = {
  text: string
  /** The text before the last change; none when there is nothing to go back to. */
  previous?: string
  written_by?: 'person' | 'agent'
  written_at?: number
}

/** The id that stands for the cards that have no milestone, as a group of their own. */
export const NO_MILESTONE = '~none'

/** How far a milestone is: its cards done, among all its cards. */
export function progress(cards: Card[], milestone: string): { done: number; all: number } {
  const mine = cards.filter((card) => card.milestone === milestone)
  return { done: mine.filter((card) => card.column === 'done').length, all: mine.length }
}

/** The cards of the milestone chosen, all of them when none is; `NO_MILESTONE` gives those that have none. */
export function inMilestone(cards: Card[], milestone: string | null): Card[] {
  if (milestone === null) return cards
  if (milestone === NO_MILESTONE) return cards.filter((card) => !card.milestone)
  return cards.filter((card) => card.milestone === milestone)
}

export type MilestoneState = 'reached' | 'doing' | 'idle'

/**
 * Where a milestone stands, never typed: reached when the person said so, else in progress once one of its cards has
 * left "to do". Several may be in progress at once.
 */
export function stateOf(cards: Card[], milestone: Milestone): MilestoneState {
  if (milestone.reached_at !== undefined) return 'reached'
  return cards.some((card) => card.milestone === milestone.id && card.column !== 'todo') ? 'doing' : 'idle'
}

const DAY = /^(\d{4})-(\d{2})-(\d{2})$/
const MS_PER_DAY = 86_400_000

/** A day as a number of days since 1970 (UTC, so that no hour of the clock moves it); null when it is not a day. */
export function dayIndex(day: string | undefined): number | null {
  const parts = day ? DAY.exec(day) : null
  if (!parts) return null
  const at = Date.UTC(Number(parts[1]), Number(parts[2]) - 1, Number(parts[3]))
  return Number.isNaN(at) ? null : Math.round(at / MS_PER_DAY)
}

/** The day `index` as `YYYY-MM-DD`. */
export function dayOf(index: number): string {
  return new Date(index * MS_PER_DAY).toISOString().slice(0, 10)
}

/** The days a milestone covers: a milestone with one day only covers that day; none when it has no day. */
export function daysOf(milestone: Milestone): { from: number; to: number } | null {
  const start = dayIndex(milestone.starts_on)
  const due = dayIndex(milestone.due_on)
  const from = start ?? due
  const to = due ?? start
  if (from === null || to === null) return null
  return { from: Math.min(from, to), to: Math.max(from, to) }
}

/** The milestones with a day, the earliest first, and those with none, each in the order they came. */
export function sortedByDay(milestones: Milestone[]): { dated: Milestone[]; undated: Milestone[] } {
  const dated = milestones
    .filter((milestone) => daysOf(milestone) !== null)
    .sort((a, b) => (daysOf(a)?.from ?? 0) - (daysOf(b)?.from ?? 0) || (daysOf(a)?.to ?? 0) - (daysOf(b)?.to ?? 0))
  return { dated, undated: milestones.filter((milestone) => daysOf(milestone) === null) }
}

/** The whole months a timeline shows for `milestones`: from the first day of the earliest to the last of the latest. */
export function timelineSpan(milestones: Milestone[]): { from: number; to: number } | null {
  const all = milestones.map(daysOf).filter((days): days is { from: number; to: number } => days !== null)
  if (all.length === 0) return null
  const first = new Date(Math.min(...all.map((days) => days.from)) * MS_PER_DAY)
  const last = new Date(Math.max(...all.map((days) => days.to)) * MS_PER_DAY)
  return {
    from: Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), 1) / MS_PER_DAY,
    to: Date.UTC(last.getUTCFullYear(), last.getUTCMonth() + 1, 0) / MS_PER_DAY,
  }
}

/** The first day of each month inside `span`, with its place on the timeline in percent. */
export function monthStarts(span: { from: number; to: number }): { index: number; left: number }[] {
  const total = span.to - span.from + 1
  const starts: { index: number; left: number }[] = []
  const cursor = new Date(span.from * MS_PER_DAY)
  while (true) {
    const index = Date.UTC(cursor.getUTCFullYear(), cursor.getUTCMonth(), 1) / MS_PER_DAY
    if (index > span.to) break
    starts.push({ index, left: ((index - span.from) / total) * 100 })
    cursor.setUTCMonth(cursor.getUTCMonth() + 1, 1)
  }
  return starts
}

/** Where a milestone's bar sits on a timeline: its left edge and its width, in percent. */
export function barPlace(milestone: Milestone, span: { from: number; to: number }): { left: number; width: number } | null {
  const days = daysOf(milestone)
  if (!days) return null
  const total = span.to - span.from + 1
  return { left: ((days.from - span.from) / total) * 100, width: ((days.to - days.from + 1) / total) * 100 }
}

/** The days of a month in weeks that begin on Monday, each as `YYYY-MM-DD`; null for the empty places around. */
export function monthWeeks(year: number, month: number): (string | null)[][] {
  const first = new Date(Date.UTC(year, month, 1))
  const lead = (first.getUTCDay() + 6) % 7
  const length = new Date(Date.UTC(year, month + 1, 0)).getUTCDate()
  const cells: (string | null)[] = [
    ...Array<null>(lead).fill(null),
    ...Array.from({ length }, (_, n) => dayOf(Date.UTC(year, month, n + 1) / MS_PER_DAY)),
  ]
  while (cells.length % 7 !== 0) cells.push(null)
  return Array.from({ length: cells.length / 7 }, (_, week) => cells.slice(week * 7, week * 7 + 7))
}

/** What a day holds: the milestones that begin or are due on it. */
export function marksOn(milestones: Milestone[], day: string): { milestone: Milestone; kind: 'start' | 'due' | 'both' }[] {
  const marks: { milestone: Milestone; kind: 'start' | 'due' | 'both' }[] = []
  for (const milestone of milestones) {
    const starts = milestone.starts_on === day
    const due = milestone.due_on === day
    if (starts || due) marks.push({ milestone, kind: starts && due ? 'both' : starts ? 'start' : 'due' })
  }
  return marks
}

/** The cards of each column, in the order the host gave them. */
export function byColumn(cards: Card[]): Record<Column, Card[]> {
  const columns: Record<Column, Card[]> = { todo: [], doing: [], checking: [], done: [] }
  // A column a newer host knows and this page does not is not drawn.
  for (const card of cards) columns[card.column]?.push(card)
  return columns
}

/** `cards` with the card `id` in `column` at `place` (the bottom without one, or past it); the same list when there is none. */
export function withMove(cards: Card[], id: string, column: Column, place?: number): Card[] {
  const moved = cards.find((card) => card.id === id)
  if (!moved) return cards
  const others = cards.filter((card) => card.id !== id)
  const target = others.filter((card) => card.column === column)
  const below = place === undefined ? undefined : target[place]
  const at = below ? others.indexOf(below) : others.length
  return [...others.slice(0, at), { ...moved, column }, ...others.slice(at)]
}

/** The start of a card's text as a line to read on the board: without the marks of its Markdown. */
export function excerpt(text: string): string {
  return (
    text
      // A card shows two lines: nothing past this can be seen.
      .slice(0, 400)
      .split('\n')
      .map((line) =>
        line
          .replace(/^\s{0,3}(#{1,6}\s+|>\s?|[-*+]\s+(\[[ xX]\]\s+)?|\d+[.)]\s+|```.*)/, '')
          .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
          .replace(/(\*\*|__|~~|`)/g, '')
          .trim(),
      )
      .filter(Boolean)
      .join(' · ')
  )
}

/** Where a card dropped at the height `y` goes: below each card whose middle is above it. */
export function placeAt(middles: number[], y: number): number {
  return middles.filter((middle) => middle < y).length
}
