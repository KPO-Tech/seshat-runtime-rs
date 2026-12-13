/** The side a tooltip asks for; it flips when the window has no room there. */
export type TooltipSide = 'right' | 'left' | 'top' | 'bottom'

/** The trigger's box, as `getBoundingClientRect` gives it. */
export type TooltipAnchor = { left: number; top: number; right: number; bottom: number }

/** What the window says of itself. */
export type TooltipViewport = { width: number; height: number }

/** Where the bubble is drawn, as `position: fixed` takes it. */
export type TooltipPosition = { left: number; top: number; transform: string }

/** The gap between the entry and its bubble. */
const GAP = 8

/** The room a bubble may need beside its entry, or above and below it; enough to choose a side, not its real size. */
const BESIDE = 200
const ABOVE_BELOW = 80

/**
 * Where a tooltip goes: beside its entry (centred on it) or above and below it (aligned on its left), on the side asked
 * unless the window has no room there. It then takes the side with room, and keeps the asked one when neither has room.
 */
export function tooltipPlacement(anchor: TooltipAnchor, side: TooltipSide, viewport: TooltipViewport, gap = GAP): TooltipPosition {
  if (side === 'right' || side === 'left') {
    const roomRight = viewport.width - anchor.right - gap
    const roomLeft = anchor.left - gap
    let chosen = side
    if (side === 'right' && roomRight < BESIDE && roomLeft >= BESIDE) chosen = 'left'
    if (side === 'left' && roomLeft < BESIDE && roomRight >= BESIDE) chosen = 'right'
    const top = anchor.top + (anchor.bottom - anchor.top) / 2
    return chosen === 'right'
      ? { left: anchor.right + gap, top, transform: 'translateY(-50%)' }
      : { left: anchor.left - gap, top, transform: 'translate(-100%, -50%)' }
  }
  const roomBelow = viewport.height - anchor.bottom - gap
  const roomAbove = anchor.top - gap
  let chosen = side
  if (side === 'bottom' && roomBelow < ABOVE_BELOW && roomAbove >= ABOVE_BELOW) chosen = 'top'
  if (side === 'top' && roomAbove < ABOVE_BELOW && roomBelow >= ABOVE_BELOW) chosen = 'bottom'
  return chosen === 'bottom'
    ? { left: anchor.left, top: anchor.bottom + gap, transform: 'none' }
    : { left: anchor.left, top: anchor.top - gap, transform: 'translateY(-100%)' }
}
