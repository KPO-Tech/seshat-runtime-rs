import type { BoardCall } from '@renderer/lib/boardTools'
import type { Column } from '@renderer/lib/board'

type Translate = (key: string, options?: Record<string, unknown>) => string

// Each key is written out, because a key built from a variable cannot be checked against the catalogues.
export function columnName(column: Column, t: Translate): string {
  switch (column) {
    case 'todo':
      return t('shell:pages.projects.detail.board.todo')
    case 'doing':
      return t('shell:pages.projects.detail.board.doing')
    case 'checking':
      return t('shell:pages.projects.detail.board.checking')
    case 'done':
      return t('shell:pages.projects.detail.board.done')
  }
}

function verbLabel({ verb, state, reaching }: BoardCall, t: Translate): string {
  switch (verb) {
    case 'addMilestone':
      return state === 'doing' ? t('chat.tools.board.addMilestone.doing') : state === 'done' ? t('chat.tools.board.addMilestone.done') : t('chat.tools.board.addMilestone.not')
    case 'updateMilestone':
      if (reaching) {
        return state === 'doing' ? t('chat.tools.board.reach.doing') : state === 'done' ? t('chat.tools.board.reach.done') : t('chat.tools.board.reach.not')
      }
      return state === 'doing' ? t('chat.tools.board.updateMilestone.doing') : state === 'done' ? t('chat.tools.board.updateMilestone.done') : t('chat.tools.board.updateMilestone.not')
    case 'setBrief':
      return state === 'doing' ? t('chat.tools.board.setBrief.doing') : state === 'done' ? t('chat.tools.board.setBrief.done') : t('chat.tools.board.setBrief.not')
    case 'read':
      return state === 'doing' ? t('chat.tools.board.read.doing') : state === 'done' ? t('chat.tools.board.read.done') : t('chat.tools.board.read.not')
    case 'add':
      return state === 'doing' ? t('chat.tools.board.add.doing') : state === 'done' ? t('chat.tools.board.add.done') : t('chat.tools.board.add.not')
    case 'update':
      return state === 'doing' ? t('chat.tools.board.update.doing') : state === 'done' ? t('chat.tools.board.update.done') : t('chat.tools.board.update.not')
    case 'move':
      return state === 'doing' ? t('chat.tools.board.move.doing') : state === 'done' ? t('chat.tools.board.move.done') : t('chat.tools.board.move.not')
  }
}

/** The line of a call of the board: what it did, the card it did it to, and the column (or how many cards were read). */
export function boardRow(call: BoardCall, t: Translate): { label: string; detail: string; meta: string } {
  const count = call.overview?.board.reduce((sum, held) => sum + held.cards.length, 0)
  const where = call.column ? columnName(call.column, t) : ''
  return {
    label: verbLabel(call, t),
    detail: call.title,
    meta: count !== undefined ? t('chat.tools.board.cards', { count }) : call.verb === 'move' && where ? `→ ${where}` : where,
  }
}
