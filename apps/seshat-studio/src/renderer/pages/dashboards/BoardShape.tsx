// The picture of a dashboard on its card: where its tiles are and what each one draws, never a value.
import { Plus } from '@icon-park/react'
import type { ListedBoard } from '@renderer/analytics/dashboardApi'

const ink = 'bg-[color-mix(in_srgb,var(--accent-primary)_38%,transparent)]'
const BARS = [55, 90, 40, 70, 30]

function Sketch({ kind }: { kind: ListedBoard['tiles'][number]['kind'] }) {
  if (kind === 'heading') return <span className="h-[5px] w-1/3 rounded-full bg-[var(--border-strong)]" />
  if (kind === 'divider') return <span className="h-px w-full bg-[var(--border-strong)]" />
  if (kind === 'figure') return <span className={`h-[5px] w-2/5 rounded-full ${ink}`} />
  if (kind === 'chart')
    return (
      <span className="flex h-full w-full items-end gap-[3px]">
        {BARS.map((height) => (
          <span key={height} className={`flex-1 rounded-t-[2px] ${ink}`} style={{ height: `${height}%` }} />
        ))}
      </span>
    )
  return (
    <span className="flex w-full flex-col gap-[3px]">
      {[0, 1, 2].map((line) => (
        <span key={line} className="h-[3px] w-full rounded-full bg-[var(--border-strong)]" />
      ))}
    </span>
  )
}

export function BoardShape({ tiles, label, onClick }: { tiles: ListedBoard['tiles']; label: string; onClick: () => void }) {
  return (
    <button type="button" aria-label={label} onClick={onClick} className="grid h-[170px] w-full cursor-pointer content-start gap-x-1 gap-y-1.5 overflow-hidden border-0 bg-[color-mix(in_srgb,var(--accent-primary)_4%,transparent)] p-3" style={{ gridTemplateColumns: 'repeat(24, minmax(0, 1fr))', gridAutoRows: 5 }}>
      {tiles.length === 0 && (
        <span style={{ gridColumn: '1 / -1', gridRow: 'span 14' }} className="flex items-center justify-center rounded-[8px] border border-dashed border-[var(--border-strong)] text-[var(--text-muted)]">
          <Plus size={22} />
        </span>
      )}
      {tiles.filter((tile) => (tile.page ?? 1) === 1).map((tile) => (
        <span
          key={tile.id}
          className="flex min-h-0 min-w-0 flex-col justify-center overflow-hidden rounded-[5px] border border-[var(--border-soft)] bg-[var(--surface-panel)] px-1.5 py-[3px]"
          style={{ gridColumn: `${Math.round(tile.x) + 1} / span ${Math.max(1, Math.round(tile.w))}`, gridRow: `${Math.round(tile.y) + 1} / span ${Math.max(1, Math.round(tile.h))}` }}
        >
          <Sketch kind={tile.kind} />
        </span>
      ))}
    </button>
  )
}
