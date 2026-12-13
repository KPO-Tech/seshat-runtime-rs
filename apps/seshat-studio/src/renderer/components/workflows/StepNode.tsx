import { Handle, Position, type NodeProps, type Node } from '@xyflow/react'
import { useTranslation } from 'react-i18next'
import { StepIcon } from './workflowIcons'
import type { StepNodeData } from './workflowGraph'

const POSITIONS = { left: Position.Left, right: Position.Right, top: Position.Top, bottom: Position.Bottom }

/** A step of a workflow on the canvas: its number, its name, what it is for in a line, and whether it may change files. */
export function StepNode({ data, selected }: NodeProps<Node<StepNodeData>>) {
  const { t } = useTranslation('workflows')
  const { step, index } = data
  return (
    <div
      className={`w-[220px] cursor-pointer rounded-xl border bg-[var(--surface-panel)] p-3 text-left shadow-sm transition-colors ${
        selected ? 'border-[var(--accent-primary)] ring-1 ring-[var(--accent-primary)]' : 'border-[var(--border-soft)] hover:border-[var(--border-strong)]'
      }`}
    >
      {/* A line leaves and enters by the side that faces the next step; a loop has its own points. */}
      {data.handles.map((handle) => (
        <Handle
          key={handle.id}
          id={handle.id}
          type={handle.type}
          position={POSITIONS[handle.side]}
          style={handle.side === 'left' || handle.side === 'right' ? { top: `${handle.offset}%` } : { left: `${handle.offset}%` }}
          className={`!h-2 !w-2 !border-0 ${handle.loop ? '!bg-[var(--accent-primary)]' : '!bg-[var(--border-strong)]'}`}
        />
      ))}
      <div className="flex items-center gap-2 text-[var(--text-primary)]">
        <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-[var(--surface-muted)] text-[var(--text-secondary)]">
          <StepIcon kind={step.kind} />
        </span>
        <span className="text-[11px] text-[var(--text-faint)]">{index + 1}</span>
        <span className="text-[14px] font-medium">{t(`steps.${step.kind}.name`, { defaultValue: step.kind })}</span>
      </div>
      <p className="m-0 mt-2 text-[12px] leading-snug text-[var(--text-secondary)]">{t(`steps.${step.kind}.about`, { defaultValue: '' })}</p>
      <div className="mt-2 flex flex-wrap gap-1.5 text-[11px]">
        <span className="rounded-full bg-[var(--surface-muted)] px-2 py-0.5 text-[var(--text-secondary)]">{t(`access.${step.access}.short`, { defaultValue: step.access })}</span>
        {step.writes && <span className="rounded-full bg-[var(--accent-subtle)] px-2 py-0.5 text-[var(--accent-text)]">{t('step.writes')}</span>}
      </div>
    </div>
  )
}
