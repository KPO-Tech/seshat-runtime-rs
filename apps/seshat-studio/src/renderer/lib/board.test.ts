import { describe, expect, it } from 'vitest'
import {
  addedByAgent,
  barPlace,
  byColumn,
  dayIndex,
  dayOf,
  daysOf,
  excerpt,
  inMilestone,
  marksOn,
  monthStarts,
  monthWeeks,
  NO_MILESTONE,
  placeAt,
  progress,
  sortedByDay,
  stateOf,
  timelineSpan,
  withMove,
  type Card,
  type Column,
  type Milestone,
} from './board'

const card = (id: string, column: Column): Card => ({ id, title: id, column, created_at: 1, updated_at: 1, moves: [] })
const shown = (cards: Card[]) => {
  const columns = byColumn(cards)
  return Object.entries(columns).map(([column, held]) => `${column}:${held.map((one) => one.id).join('')}`)
}

describe('the board', () => {
  const cards = [card('a', 'todo'), card('b', 'todo'), card('c', 'todo'), card('d', 'done')]

  it('groups the cards by column, in their order', () => {
    expect(shown(cards)).toEqual(['todo:abc', 'doing:', 'checking:', 'done:d'])
    // A column of a later host is left out, not drawn somewhere else.
    expect(shown([...cards, card('e', 'later' as Column)])).toEqual(['todo:abc', 'doing:', 'checking:', 'done:d'])
  })

  it('moves a card to a place counted without it', () => {
    expect(shown(withMove(cards, 'c', 'todo', 0))[0]).toBe('todo:cab')
    expect(shown(withMove(cards, 'a', 'todo', 1))[0]).toBe('todo:bac')
    expect(shown(withMove(cards, 'a', 'todo', 2))[0]).toBe('todo:bca')
    expect(shown(withMove(cards, 'a', 'todo'))[0]).toBe('todo:bca')
    expect(shown(withMove(cards, 'a', 'todo', 9))[0]).toBe('todo:bca')
    expect(shown(withMove(cards, 'b', 'done', 0))).toEqual(['todo:ac', 'doing:', 'checking:', 'done:bd'])
    expect(shown(withMove(cards, 'b', 'done'))).toEqual(['todo:ac', 'doing:', 'checking:', 'done:db'])
    expect(shown(withMove(cards, 'b', 'doing', 3))).toEqual(['todo:ac', 'doing:b', 'checking:', 'done:d'])
    expect(withMove(cards, 'none', 'done')).toBe(cards)
  })

  it('reads a card text as a line, without the marks of its Markdown', () => {
    expect(excerpt('## To do\n- List the **risks**\n2. Cost a `first` prototype\n\n> Done when [the note](https://x.test) is read.')).toBe(
      'To do · List the risks · Cost a first prototype · Done when the note is read.',
    )
    expect(excerpt('- [x] ~~old~~\n```rust\nfn main() {}\n```')).toBe('old · fn main() {}')
    // What only looks like a mark stays.
    expect(excerpt('a_b, 2 * 3, issue #4, 1.5 s')).toBe('a_b, 2 * 3, issue #4, 1.5 s')
    expect(excerpt('')).toBe('')
  })

  it('places a dropped card below each card whose middle is above it', () => {
    expect(placeAt([], 40)).toBe(0)
    expect(placeAt([50, 150], 40)).toBe(0)
    expect(placeAt([50, 150], 60)).toBe(1)
    expect(placeAt([50, 150], 400)).toBe(2)
  })
})

describe('the milestones', () => {
  const cards = [
    { ...card('a', 'done'), milestone: 'm1' },
    { ...card('b', 'todo'), milestone: 'm1' },
    { ...card('c', 'done'), milestone: 'm2' },
    card('d', 'doing'),
  ]

  it('counts how far a milestone is from its cards', () => {
    expect(progress(cards, 'm1')).toEqual({ done: 1, all: 2 })
    expect(progress(cards, 'm2')).toEqual({ done: 1, all: 1 })
    expect(progress(cards, 'gone')).toEqual({ done: 0, all: 0 })
  })

  it('keeps the cards of the one chosen, or all of them', () => {
    expect(inMilestone(cards, null)).toBe(cards)
    expect(inMilestone(cards, 'm1').map((one) => one.id)).toEqual(['a', 'b'])
    // A card with no milestone belongs to none that is chosen.
    expect(inMilestone(cards, 'gone')).toEqual([])
  })
})

describe('the milestones over time', () => {
  const milestone = (id: string, fields: Partial<Milestone> = {}): Milestone => ({ id, title: id, created_at: 1, updated_at: 1, ...fields })
  const mine = (id: string, column: Column, of: string): Card => ({ ...card(id, column), milestone: of })

  it('keeps the cards with no milestone as a group of their own', () => {
    const all = [mine('a', 'todo', 'm1'), card('b', 'doing')]
    expect(inMilestone(all, NO_MILESTONE).map((one) => one.id)).toEqual(['b'])
  })

  it('is reached on the persons word, else in progress once a card left "to do", several at once', () => {
    const cards = [mine('a', 'todo', 'm1'), mine('b', 'doing', 'm2'), mine('c', 'done', 'm3')]
    expect(stateOf(cards, milestone('m1'))).toBe('idle')
    expect(stateOf(cards, milestone('m2'))).toBe('doing')
    expect(stateOf(cards, milestone('m3'))).toBe('doing')
    expect(stateOf(cards, milestone('m2', { reached_at: 5 }))).toBe('reached')
    expect(stateOf(cards, milestone('none'))).toBe('idle')
  })

  it('reads days, a milestone with one day covering only it', () => {
    expect(dayOf(dayIndex('2026-12-06') ?? 0)).toBe('2026-12-06')
    expect(dayIndex('2026-12-07')! - dayIndex('2026-12-06')!).toBe(1)
    expect(dayIndex('soon')).toBeNull()
    expect(dayIndex(undefined)).toBeNull()
    const span = (fields: Partial<Milestone>) => daysOf(milestone('x', fields))
    expect(span({})).toBeNull()
    expect(span({ starts_on: '2026-12-06', due_on: '2026-12-08' })).toEqual({ from: dayIndex('2026-12-06'), to: dayIndex('2026-12-08') })
    expect(span({ due_on: '2026-12-08' })).toEqual({ from: dayIndex('2026-12-08'), to: dayIndex('2026-12-08') })
  })

  it('puts the dated milestones first by day and the others apart, none lost', () => {
    const list = [milestone('c'), milestone('b', { starts_on: '2026-12-20' }), milestone('a', { starts_on: '2026-12-01', due_on: '2026-12-05' }), milestone('d')]
    const { dated, undated } = sortedByDay(list)
    expect(dated.map((one) => one.id)).toEqual(['a', 'b'])
    expect(undated.map((one) => one.id)).toEqual(['c', 'd'])
  })

  it('lays a timeline over whole months, a bar from its first day to its last', () => {
    const list = [milestone('a', { starts_on: '2026-12-06', due_on: '2026-12-31' }), milestone('c', { starts_on: '2027-01-05', due_on: '2027-01-15' }), milestone('x')]
    const span = timelineSpan(list)!
    expect([dayOf(span.from), dayOf(span.to)]).toEqual(['2026-12-01', '2027-01-31'])
    expect(timelineSpan([milestone('x')])).toBeNull()
    expect(monthStarts(span).map((one) => dayOf(one.index))).toEqual(['2026-12-01', '2027-01-01'])
    expect(monthStarts(span)[0].left).toBe(0)
    const place = barPlace(list[0], span)!
    const total = 62
    expect(place.left).toBeCloseTo((5 / total) * 100)
    expect(place.width).toBeCloseTo((26 / total) * 100)
    expect(barPlace(milestone('x'), span)).toBeNull()
  })

  it('draws a month in weeks that begin on Monday, with the marks of each day', () => {
    // December 2026 begins on a Tuesday and ends on a Thursday.
    const weeks = monthWeeks(2026, 11)
    expect(weeks.every((week) => week.length === 7)).toBe(true)
    expect(weeks[0].slice(0, 2)).toEqual([null, '2026-12-01'])
    expect(weeks.flat().filter(Boolean)).toHaveLength(31)
    expect(weeks.at(-1)?.slice(-3)).toEqual([null, null, null])
    expect(monthWeeks(2028, 1).flat().filter(Boolean)).toHaveLength(29)
    const list = [milestone('a', { starts_on: '2026-12-06', due_on: '2026-12-31' }), milestone('b', { starts_on: '2026-12-31', due_on: '2026-12-31' }), milestone('c', { due_on: '2026-12-06' })]
    expect(marksOn(list, '2026-12-06').map((one) => [one.milestone.id, one.kind])).toEqual([['a', 'start'], ['c', 'due']])
    expect(marksOn(list, '2026-12-31').map((one) => [one.milestone.id, one.kind])).toEqual([['a', 'due'], ['b', 'both']])
    expect(marksOn(list, '2026-12-07')).toEqual([])
  })
})

describe('what an agent added', () => {
  const base = { id: 'x', title: 'x', created_at: 1, updated_at: 1 }
  it('says who added a card or a milestone, from what was kept, else from the first move', () => {
    expect(addedByAgent({ ...base, column: 'todo', moves: [], created_by: 'agent' })).toBe(true)
    expect(addedByAgent({ ...base, column: 'todo', moves: [{ at: 1, to: 'todo', by: 'agent' }], created_by: 'person' })).toBe(false)
    // Written before it was kept: the first move, the one that put it on the board, tells.
    expect(addedByAgent({ ...base, column: 'doing', moves: [{ at: 1, to: 'todo', by: 'agent' }, { at: 2, from: 'todo', to: 'doing', by: 'person' }] })).toBe(true)
    expect(addedByAgent({ ...base, column: 'doing', moves: [{ at: 1, to: 'todo', by: 'person' }, { at: 2, from: 'todo', to: 'doing', by: 'agent' }] })).toBe(false)
    expect(addedByAgent({ ...base, column: 'todo', moves: [] })).toBe(false)
    expect(addedByAgent({ ...base })).toBe(false)
    expect(addedByAgent({ ...base, created_by: 'agent' })).toBe(true)
  })
})
