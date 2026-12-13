import { useLayoutEffect, useState, type RefObject } from 'react'

/**
 * The height that shows the first `rows` rows of a scrolling list, measured on the rows themselves (14.17d): a list
 * longer than that scrolls instead of growing. `selector` names the rows inside the list; the list's own top and
 * bottom padding are counted. Undefined while there are no more rows than that, so a short list keeps its own height.
 */
export function useVisibleRows(list: RefObject<HTMLElement | null>, rows: number, selector: string, deps: readonly unknown[]): number | undefined {
  const [height, setHeight] = useState<number | undefined>(undefined)
  useLayoutEffect(() => {
    const element = list.current
    if (!element) return
    const measure = () => {
      const all = Array.from(element.querySelectorAll<HTMLElement>(selector))
      if (all.length <= rows) {
        setHeight(undefined)
        return
      }
      const style = getComputedStyle(element)
      const padding = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom)
      const first = all[0].getBoundingClientRect().top
      const last = all[rows - 1].getBoundingClientRect().bottom
      setHeight(Math.ceil(last - first + padding))
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps)
  return height
}
