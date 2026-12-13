import { useCallback, useEffect, useRef, useState } from 'react'

// How many cards a row of the skills grid holds at the width the page has, so a section can show a whole number of rows (two) and
// not leave the right of the page empty. It mirrors the CSS `repeat(auto-fill, minmax(min, 1fr))` with a `gap`.

/** The columns `auto-fill` makes in `width` pixels: as many `min`-wide cards as fit with the gaps between them, at least one. */
export function columnsFor(width: number, min = 250, gap = 12): number {
  if (!Number.isFinite(width) || width <= 0) return 1
  return Math.max(1, Math.floor((width + gap) / (min + gap)))
}

/** The columns of the grid in the element given the returned `ref`, kept up to date as the window is resized. */
export function useGridColumns(min = 250, gap = 12): { ref: (node: HTMLElement | null) => void; columns: number } {
  const [columns, setColumns] = useState(4)
  const observer = useRef<ResizeObserver | null>(null)
  const ref = useCallback(
    (node: HTMLElement | null) => {
      observer.current?.disconnect()
      observer.current = null
      if (!node) return
      setColumns(columnsFor(node.clientWidth, min, gap))
      observer.current = new ResizeObserver(() => setColumns(columnsFor(node.clientWidth, min, gap)))
      observer.current.observe(node)
    },
    [min, gap]
  )
  useEffect(() => () => observer.current?.disconnect(), [])
  return { ref, columns }
}
