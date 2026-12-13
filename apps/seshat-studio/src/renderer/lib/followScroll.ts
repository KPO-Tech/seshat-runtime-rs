/** How near the end the reader must be for the conversation to follow its end again. */
export const FOLLOW_DISTANCE = 60

/**
 * Whether the chat keeps following its end after a scroll event. Only the reader's own move stops it. The distance to the end alone says
 * nothing: while an answer is written the content grows between two frames, so the chat's own scroll, and the jump of the button that goes
 * back down, land more than a few lines short of the end; reading that as the reader leaving stopped the follow with nobody touching
 * anything. The chat only ever scrolls down, so a move up is the reader's (wheel, scrollbar, a selection dragged up).
 */
/**
 * Whether the chat keeps following its end after the reader presses on something in the conversation. Away from the end, they are working
 * with what they see (answering a quiz, flipping a card, moving a slider): what that makes grow must not carry the view to the end.
 */
/** How far from the end the reader must be before a way back down is offered. */
export const JUMP_DISTANCE = 240

/** Whether the way back down is offered: the reader is far from the end (measured when they scroll, and when the conversation grows below them). */
export function isAway(distance: number): boolean {
  return distance > JUMP_DISTANCE
}

/** Whether a conversation that has just got its messages is to be shown from its end: once, when it first has some (it is opened at its latest message, not at its first). */
export function shouldScrollOnOpen(alreadyDone: boolean, messageCount: number): boolean {
  return !alreadyDone && messageCount > 0
}

export function followAfterPress(following: boolean, distance: number): boolean {
  return distance > FOLLOW_DISTANCE ? false : following
}

export function followAfterScroll(following: boolean, move: { top: number; lastTop: number; distance: number }): boolean {
  if (move.top < move.lastTop && move.distance > FOLLOW_DISTANCE) return false
  if (move.top > move.lastTop && move.distance <= FOLLOW_DISTANCE) return true
  return following
}
