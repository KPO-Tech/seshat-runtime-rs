// The column of a tree beside a file, as wide as the person drags it (the GitHub panel's Source, a conversation's Files).
import { useRef, type MouseEvent as ReactMouseEvent, type ReactNode } from 'react'
import { TREE_WIDTH } from './treeWidth'

type Props = {
  /** None until the person drags it: the tree is then at its narrowest, the room left to the file. */
  width: number | null
  onWidth: (width: number) => void
  resizeLabel: string
  children: ReactNode
}

export function TreeColumn({ width, onWidth, resizeLabel, children }: Props) {
  const column = useRef<HTMLDivElement>(null)
  const from = useRef({ x: 0, width: 0 })

  function drag(event: ReactMouseEvent) {
    event.preventDefault()
    from.current = { x: event.clientX, width: column.current?.offsetWidth ?? 0 }
    const move = (next: MouseEvent) => onWidth(from.current.width + next.clientX - from.current.x)
    const stop = () => {
      document.removeEventListener('mousemove', move)
      document.removeEventListener('mouseup', stop)
    }
    document.addEventListener('mousemove', move)
    document.addEventListener('mouseup', stop)
  }

  return (
    // Never more than half the panel, however narrow it is made.
    <div ref={column} className="relative flex max-w-[50%] shrink-0 flex-col border-r border-[var(--border-soft)]" style={{ width: width ?? TREE_WIDTH.least }}>
      {children}
      <div role="separator" aria-orientation="vertical" aria-label={resizeLabel} className="absolute bottom-0 right-[-4px] top-0 z-10 w-2 cursor-col-resize hover:bg-[color-mix(in_srgb,var(--accent-primary)_35%,transparent)]" onMouseDown={drag} />
    </div>
  )
}
