import { Fragment, useEffect, useRef } from 'react'
import { Left } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { MessageItem } from '@renderer/components/chat/messages/MessageItem'
import type { Role } from '@renderer/lib/roles'
import { wokenBy } from '@renderer/lib/teamWork'
import { Close } from '@renderer/pages/projects/icons'
import { Avatar } from './Avatar'
import { iconButton, panel, panelHeader } from './look'
import { useRoleConversation } from './useRoleConversation'

type Props = {
  teamId: string
  projectId: string | null | undefined
  role: Role
  working: boolean
  onBack: () => void
  onClose: () => void
}

/** A member's conversation, read only, drawn as the chat draws one (29.2). The person writes to it from the journal. */
export function RoleConversation({ teamId, projectId, role, working, onBack, onClose }: Props) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.teams.conversation.${name}`
  const { read, unread } = useRoleConversation(teamId, projectId, role.id, working)
  const end = useRef<HTMLDivElement>(null)
  const count = read?.messages.length ?? 0

  useEffect(() => {
    end.current?.scrollIntoView({ block: 'end' })
  }, [count])

  return (
    <aside
      aria-label={role.name}
      onKeyDown={(event) => event.key === 'Escape' && !event.defaultPrevented && onClose()}
      className={`${panel} w-[460px]`}
    >
      <div className={panelHeader}>
        <button type="button" className={iconButton} onClick={onBack} title={t(key('back'))} aria-label={t(key('back'))}>
          <Left size={14} />
        </button>
        <Avatar id={role.id} name={role.name} />
        <span className="min-w-0 flex-1 truncate text-[13.5px] font-semibold text-[var(--text-primary)]">{role.name}</span>
        {working && <span className="shrink-0 text-[11px] text-[var(--text-muted)]">{t('pages.teams.journal.state.working')}</span>}
        <button type="button" className={iconButton} onClick={onClose} title={t('pages.projects.detail.team.close')} aria-label={t('pages.projects.detail.team.close')}>
          <Close size={14} />
        </button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-2.5">
        {unread && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{unread}</p>}
        {read && read.messages.length === 0 && <p className="m-0 text-[12.5px] text-[var(--text-muted)]">{t(key('empty'))}</p>}
        {read?.sessionId &&
          read.messages.map((message, index) => {
            const id = message.id ?? `${read.sessionId}-${index}`
            const brought = wokenBy(message)
            const item = (
              <MessageItem
                message={message}
                sessionId={read.sessionId ?? undefined}
                isFirst={index === 0}
                compact={message.role !== 'user'}
                endsTurn={index === read.messages.length - 1}
                autoExpandTools
              />
            )
            if (brought === null) return <Fragment key={id}>{item}</Fragment>
            // The text the host wakes a role with is written for the model: folded to a line, whole when opened.
            return (
              <details key={id} className="shrink-0">
                <summary className="cursor-pointer text-[12px] text-[var(--text-muted)] hover:text-[var(--text-primary)]">{t(key('woken'), { count: brought })}</summary>
                {item}
              </details>
            )
          })}
        <div ref={end} />
      </div>
    </aside>
  )
}
