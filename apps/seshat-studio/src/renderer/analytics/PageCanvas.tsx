// The page of a dashboard (phase 33, 33.11, after Power BI's canvas): a sheet of 1280 by 720 in the middle of a darker desk, always
// seen whole. A page holding more than its height grows, and is reduced to stay whole.
import { useEffect, useRef, useState } from 'react'
import './analytics.css'
import { PAGE_PAD, PAGE_WIDTH, pageHeight, type Paper } from './dashboardLayout'

const MARGIN = 24

export function pageScale(width: number, height: number, sheet: number): number {
  if (!width || !height) return 1
  return Math.max(0.2, Math.min(2, (width - 2 * MARGIN) / PAGE_WIDTH, (height - 2 * MARGIN) / sheet))
}

/** `rows` is what the page's tiles take; `foot` stands under the desk and is told how much the page is magnified. */
export function PageCanvas({ rows, paper, foot, children }: { rows: number; paper: Paper; foot: (scale: number) => React.ReactNode; children: (scale: number) => React.ReactNode }) {
  const desk = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState({ width: 0, height: 0 })
  useEffect(() => {
    const element = desk.current
    if (!element) return
    const measure = () => setSize({ width: element.clientWidth, height: element.clientHeight })
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  const height = pageHeight(rows)
  const scale = pageScale(size.width, size.height, height)
  return (
    <div className="flex h-full w-full flex-col">
      <div ref={desk} className="dashboard-desk flex min-h-0 flex-1 overflow-auto">
        <div className="relative m-auto shrink-0" style={{ width: PAGE_WIDTH * scale, height: height * scale }}>
          <div className={`dashboard-sheet absolute left-0 top-0 origin-top-left ${paper === 'white' ? 'dashboard-paper-white' : ''}`} style={{ width: PAGE_WIDTH, height, padding: PAGE_PAD, transform: `scale(${scale})`, boxSizing: 'border-box' }}>
            {children(scale)}
          </div>
        </div>
      </div>
      {foot(scale)}
    </div>
  )
}
