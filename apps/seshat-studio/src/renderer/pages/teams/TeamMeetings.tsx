import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { meetingPeople, type Meeting } from '@renderer/lib/teamWork'
import { Avatar } from './Avatar'

type Props = {
  meetings: Meeting[]
  /** The name of a member by id, `person` and `host` included. */
  name: (id: string) => string
  /** The meeting shown opened; the others are one line each. */
  openId: string | null
  onOpen: (id: string | null) => void
}

/** The team's meetings, newest first (29.5): each on one line, the one opened with its agenda, what was said, the minutes and the decision. */
export function TeamMeetings({ meetings, name, openId, onOpen }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (word: string) => `pages.teams.meetings.${word}`
  const opened = useRef<HTMLElement>(null)
  const time = new Intl.DateTimeFormat(i18n.language, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })

  useEffect(() => {
    opened.current?.scrollIntoView({ block: 'nearest' })
  }, [openId])

  if (meetings.length === 0) {
    return <p className="m-auto max-w-[220px] text-center text-[12.5px] leading-[19px] text-[var(--text-muted)]">{t(key('empty'))}</p>
  }

  return (
    <>
      {[...meetings].reverse().map((meeting) => {
        const open = meeting.id === openId
        const people = meetingPeople(meeting)
        return (
          <article key={meeting.id} ref={open ? opened : undefined} className="flex shrink-0 flex-col rounded-xl border border-[var(--border-soft)] bg-[var(--surface-muted)]">
            <button
              type="button"
              aria-expanded={open}
              onClick={() => onOpen(open ? null : meeting.id)}
              className="flex w-full cursor-pointer flex-col gap-1 rounded-xl border-0 bg-transparent px-3 py-2 text-left hover:bg-[var(--surface-hover)]"
            >
              <span className="flex w-full items-baseline gap-1.5">
                <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-[var(--text-primary)]">{meeting.title}</span>
                <span className={`shrink-0 rounded-full border px-1.5 text-[11px] ${meeting.state === 'open' ? 'border-[var(--accent-primary)] text-[var(--accent-text)]' : 'border-[var(--border-soft)] text-[var(--text-muted)]'}`}>
                  {t(key(meeting.state))}
                </span>
              </span>
              <span className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
                <span className="flex -space-x-1.5">
                  {people.map((role) => (
                    <Avatar key={role} id={role} name={name(role)} size="sm" />
                  ))}
                </span>
                <span className="min-w-0 truncate">{t(key('said'), { count: meeting.contributions.length })}</span>
                <time className="ml-auto shrink-0">{time.format(meeting.created_at * 1000)}</time>
              </span>
            </button>
            {open && (
              <div className="flex flex-col gap-2.5 border-t border-[var(--border-soft)] px-3 py-2.5 text-[12.5px] leading-[19px] text-[var(--text-primary)]">
                <section className="flex flex-col gap-0.5">
                  <h4 className="m-0 text-[11px] font-semibold text-[var(--text-muted)]">{t(key('agenda'))}</h4>
                  <MarkdownView className="!text-[12.5px] !leading-[19px]">{meeting.agenda}</MarkdownView>
                </section>
                {meeting.contributions.length > 0 && (
                  <ol className="m-0 flex list-none flex-col gap-2 p-0">
                    {meeting.contributions.map((said, index) => (
                      <li key={`${said.at}-${index}`} className="flex min-w-0 gap-2">
                        <Avatar id={said.role} name={name(said.role)} size="sm" />
                        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <span className="text-[11px] font-semibold text-[var(--text-secondary)]">{name(said.role)}</span>
                          <MarkdownView className="!text-[12.5px] !leading-[19px]">{said.text}</MarkdownView>
                        </div>
                      </li>
                    ))}
                  </ol>
                )}
                {meeting.minutes && (
                  <section className="flex flex-col gap-0.5">
                    <h4 className="m-0 text-[11px] font-semibold text-[var(--text-muted)]">
                      {t(key('minutes'), { name: name(meeting.closed_by ?? meeting.moderator) })}
                    </h4>
                    <MarkdownView className="!text-[12.5px] !leading-[19px]">{meeting.minutes}</MarkdownView>
                  </section>
                )}
                {meeting.decision && (
                  <section className="flex flex-col gap-0.5 rounded-lg bg-[var(--accent-primary)]/10 px-2.5 py-1.5">
                    <h4 className="m-0 text-[11px] font-semibold text-[var(--accent-text)]">{t(key('decision'))}</h4>
                    <MarkdownView className="!text-[12.5px] !leading-[19px]">{meeting.decision}</MarkdownView>
                  </section>
                )}
              </div>
            )}
          </article>
        )
      })}
    </>
  )
}
