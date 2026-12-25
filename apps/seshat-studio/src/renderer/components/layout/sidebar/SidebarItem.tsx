import type { ReactNode } from 'react'
import { Tooltip } from '@renderer/components/ui/Tooltip'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

type Props = {
  icon: ReactNode
  label: string
  badge?: string
  collapsed: boolean
  active?: boolean
  /** Under the entry above it: the project that is open, below Projects. */
  nested?: boolean
  /** No hint over it: something else shows when the mouse is on it. */
  quiet?: boolean
  /** Shown but not working yet: greyed, and it does nothing. */
  disabled?: boolean
  onClick: () => void
}

export function SidebarItem({ icon, label, badge, collapsed, active, nested, quiet, disabled, onClick }: Props) {
  return (
    <Tooltip label={label} disabled={!collapsed || quiet}>
      <button
        type="button"
        onClick={disabled ? undefined : onClick}
        aria-disabled={disabled || undefined}
        className={cx(
          'flex w-full cursor-pointer items-center gap-2 whitespace-nowrap rounded-lg border border-transparent px-2.5 py-[var(--list-item-pad-y)] text-[13px] font-medium text-[var(--text-secondary)] transition duration-100 hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]',
          collapsed && 'mx-auto w-9 justify-center px-0 py-2',
          nested && !collapsed && 'pl-6 font-medium',
          !active && 'bg-transparent',
          disabled && 'cursor-not-allowed opacity-40 hover:bg-transparent hover:text-[var(--text-secondary)]',
          // The active item is a card on the sidebar: the panel's surface, a hairline border, a mark on its left.
          active && !collapsed && 'rounded-l-none border-[var(--border-soft)] border-l-2 border-l-[var(--accent-mark)] bg-[var(--surface-panel)] text-[var(--text-primary)] hover:bg-[var(--surface-panel)] hover:text-[var(--text-primary)]',
          // In the rail there is no room for a mark: the active entry is a filled square.
          active && collapsed && 'bg-[var(--surface-panel)] text-[var(--text-primary)] hover:bg-[var(--surface-panel)] hover:text-[var(--text-primary)]'
        )}
        aria-label={collapsed ? label : undefined}
      >
        <span className={cx('flex shrink-0 items-center text-[var(--text-muted)]', active && 'text-[var(--accent-mark)]')}>{icon}</span>
        {!collapsed && (
          <>
            <span className="min-w-0 flex-1 overflow-hidden text-ellipsis text-left">{label}</span>
            {badge && (
              <span className="rounded-full bg-[var(--surface-muted)] px-1.5 text-[9.5px] font-bold uppercase tracking-[0.04em] text-[var(--text-muted)]">{badge}</span>
            )}
          </>
        )}
      </button>
    </Tooltip>
  )
}
