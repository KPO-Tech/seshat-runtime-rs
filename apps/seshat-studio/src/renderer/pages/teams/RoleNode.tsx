import { Handle, Position, type Node, type NodeProps } from '@xyflow/react'
import { useTranslation } from 'react-i18next'
import type { Role } from '@renderer/lib/roles'
import type { MemberState } from '@renderer/lib/teamWork'
import { Avatar } from './Avatar'

export type RoleNodeData = { role: Role; work?: MemberState } & Record<string, unknown>

const DOT: Record<MemberState['state'], string> = {
  working: 'bg-[var(--accent-primary)] [animation:mode-dot-pulse_1.4s_ease-in-out_infinite]',
  queued: 'bg-[var(--text-muted)]',
  retrying: 'bg-app-error',
}

/** A member of the team on its canvas: its name, its title, what it is doing, how much it does without asking and its skills. */
export function RoleNode({ data, selected }: NodeProps<Node<RoleNodeData>>) {
  const { t } = useTranslation('shell')
  const { role, work } = data
  return (
    <div
      className={`w-[220px] cursor-pointer rounded-xl border bg-[var(--surface-panel)] p-3 text-left shadow-sm transition-colors ${
        selected ? 'border-[var(--accent-primary)] ring-1 ring-[var(--accent-primary)]' : 'border-[var(--border-soft)] hover:border-[var(--border-strong)]'
      } ${role.enabled ? '' : 'opacity-60'}`}
    >
      {/* A line comes from the chief above and goes to the members below. */}
      <Handle type="target" position={Position.Top} className="!h-2 !w-2 !border-0 !bg-[var(--border-strong)]" />
      <Handle type="source" position={Position.Bottom} className="!h-2 !w-2 !border-0 !bg-[var(--border-strong)]" />
      <div className="flex min-w-0 items-center gap-2.5">
        <Avatar id={role.id} name={role.name} size="lg" />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[14px] font-semibold text-[var(--text-primary)]">{role.name}</div>
          <div className="truncate text-[12px] text-[var(--text-secondary)]">{role.title || t('pages.projects.detail.team.noTitle')}</div>
        </div>
      </div>
      <div className="mt-2.5 flex min-w-0 items-center gap-1.5 text-[11px]">
        <span className="truncate rounded-full bg-[var(--surface-muted)] px-2 py-0.5 text-[var(--text-secondary)]">{t(`pages.projects.detail.team.mode.${role.mode}`)}</span>
        {role.skills.length > 0 && <span className="shrink-0 rounded-full bg-[var(--surface-muted)] px-2 py-0.5 text-[var(--text-secondary)]">{t('pages.projects.detail.team.skillCount', { count: role.skills.length })}</span>}
        {work && (
          <span className="ml-auto flex shrink-0 items-center gap-1 text-[var(--text-muted)]" title={work.error}>
            <span className={`size-1.5 rounded-full ${DOT[work.state]}`} />
            {t(`pages.teams.journal.state.${work.state}`)}
          </span>
        )}
      </div>
    </div>
  )
}
