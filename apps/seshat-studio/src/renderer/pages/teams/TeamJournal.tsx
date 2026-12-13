import { useEffect, useRef, useState } from 'react'
import { Communication, Message, ProcessLine, Send } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import type { Role } from '@renderer/lib/roles'
import { askOf, firstHead, meetingOf, questionFrom, type MailMessage, type Meeting, type TeamAsk } from '@renderer/lib/teamWork'
import { Avatar } from './Avatar'
import { iconButton, panel, panelHeader } from './look'
import { runOf } from '@renderer/lib/playbooks'
import { TeamMeetings } from './TeamMeetings'
import { RunAnswerControls, TeamPlaybooks } from './TeamPlaybooks'
import type { usePlaybooks } from './usePlaybooks'

// The value of the choice that writes to everyone: no role's id can be it, since an id has no `*`.
const EVERYONE = '*'

type Props = {
  roles: Role[]
  messages: MailMessage[] | null
  /** What woken roles were refused until the person allows it: the host's messages about them get their answer. */
  asks: TeamAsk[]
  /** The team's meetings, shown in place of the journal on demand. */
  meetings: Meeting[]
  unread: string | null
  /** Whether the team can be written to: it needs a project for its members to work in. */
  writable: boolean
  onSend: (to: string | null, body: string) => Promise<void>
  onAnswer: (id: string, approve: boolean) => Promise<void>
  /** The team's playbooks and runs (29.6a), shown in place of the journal on demand. */
  playbooks: ReturnType<typeof usePlaybooks>
}

type View = 'journal' | 'meetings' | 'playbooks'
const viewIcon = { journal: Message, meetings: Communication, playbooks: ProcessLine }

/** The team's journal, everything its mailbox holds, and the composer the person writes to it with (29.3d). */
export function TeamJournal({ roles, messages, asks, meetings, unread, writable, onSend, onAnswer, playbooks }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.teams.journal.${name}`
  const [chosen, setChosen] = useState<string | null>(null)
  const [body, setBody] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [answering, setAnswering] = useState<string | null>(null)
  const [answerProblem, setAnswerProblem] = useState<{ id: string; text: string } | null>(null)
  const end = useRef<HTMLDivElement>(null)
  const composer = useRef<HTMLTextAreaElement>(null)
  // The panel shows the journal or, on demand, the team's meetings (29.5).
  const [view, setView] = useState<View>('journal')
  const [meetingId, setMeetingId] = useState<string | null>(null)
  const [runId, setRunId] = useState<string | null>(null)
  const viewTitle = (shown: View) => (shown === 'journal' ? t(key('title')) : t(`pages.teams.${shown}.title`))
  const count = messages?.length ?? 0
  const shownCount = { journal: count, meetings: meetings.length, playbooks: playbooks.playbooks?.length ?? 0 }[view]

  useEffect(() => {
    if (view === 'journal') end.current?.scrollIntoView({ block: 'end' })
  }, [count, view])

  const members = roles.filter((role) => role.enabled)
  const to = chosen === EVERYONE || members.some((role) => role.id === chosen) ? (chosen as string) : (firstHead(roles) ?? EVERYONE)
  const name = (id: string) => {
    if (id === 'person') return t(key('you'))
    if (id === 'host') return 'Seshat'
    return roles.find((role) => role.id === id)?.name ?? id
  }
  const receivers = (message: MailMessage) => {
    if (message.to === 'team') return t(key('everyone'))
    return message.to === 'person' ? t(key('you')) : message.to.roles.map(name).join(', ')
  }
  const time = new Intl.DateTimeFormat(i18n.language, { hour: '2-digit', minute: '2-digit' })
  const ready = writable && !busy && body.trim().length > 0

  const submit = async () => {
    if (!ready) return
    setBusy(true)
    setProblem(null)
    try {
      await onSend(to === EVERYONE ? null : to, body.trim())
      setBody('')
    } catch (err) {
      setProblem(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const answer = async (id: string, approve: boolean) => {
    setAnswering(id)
    setAnswerProblem(null)
    try {
      await onAnswer(id, approve)
    } catch (err) {
      setAnswerProblem({ id, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setAnswering(null)
    }
  }

  // The answer to what a woken role was refused, under the host's message that asks it (29.4).
  const askControls = (ask: TeamAsk) => {
    if (ask.state !== 'waiting') return <span className="text-[11px] text-[var(--text-muted)]">{t(key(`ask.${ask.state}`))}</span>
    const button = 'cursor-pointer rounded-md border px-2.5 py-0.5 text-[11.5px] disabled:cursor-default disabled:opacity-50'
    return (
      <div className="flex items-center gap-1.5">
        <button
          type="button"
          disabled={answering !== null}
          onClick={() => void answer(ask.id, true)}
          className={`${button} border-[var(--accent-primary)] bg-[var(--accent-primary)] text-app-on-primary hover:opacity-90`}
        >
          {t(key('ask.approve'))}
        </button>
        <button
          type="button"
          disabled={answering !== null}
          onClick={() => void answer(ask.id, false)}
          className={`${button} border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]`}
        >
          {t(key('ask.refuse'))}
        </button>
      </div>
    )
  }

  const recipient = (id: string, text: string) => (
    <button
      key={id}
      type="button"
      role="radio"
      aria-checked={to === id}
      disabled={!writable}
      onClick={() => setChosen(id)}
      className={`max-w-[140px] cursor-pointer truncate rounded-full border px-2.5 py-0.5 text-[11.5px] disabled:cursor-default ${to === id ? 'border-[var(--accent-primary)] bg-[var(--accent-primary)]/12 text-[var(--accent-text)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'}`}
    >
      {text}
    </button>
  )

  return (
    <aside aria-label={t(key('title'))} className={`${panel} w-[360px]`}>
      <div className={panelHeader}>
        <span className="min-w-0 flex-1 truncate text-[13.5px] font-semibold text-[var(--text-primary)]">{viewTitle(view)}</span>
        {shownCount > 0 && <span className="shrink-0 rounded-full bg-[var(--surface-muted)] px-2 text-[11px] text-[var(--text-muted)]">{shownCount}</span>}
        {(['journal', 'meetings', 'playbooks'] as const)
          .filter((other) => other !== view)
          .map((other) => {
            const Icon = viewIcon[other]
            return (
              <button key={other} type="button" className={iconButton} title={viewTitle(other)} aria-label={viewTitle(other)} onClick={() => setView(other)}>
                <Icon size={15} />
              </button>
            )
          })}
      </div>
      {view === 'meetings' ? (
        <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-3">
          <TeamMeetings meetings={meetings} name={name} openId={meetingId} onOpen={setMeetingId} />
        </div>
      ) : view === 'playbooks' ? (
        <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-3">
          <TeamPlaybooks
            playbooks={playbooks.playbooks}
            runs={playbooks.runs}
            unread={playbooks.unread}
            roles={roles}
            name={name}
            writable={writable}
            openRunId={runId}
            onOpenRun={setRunId}
            onSave={playbooks.save}
            onRemove={playbooks.remove}
            onStart={playbooks.start}
            onAnswer={playbooks.answer}
            onStop={playbooks.stop}
          />
        </div>
      ) : (
        <>
          <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-3">
            {unread && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{unread}</p>}
            {messages?.length === 0 && <p className="m-auto max-w-[220px] text-center text-[12.5px] leading-[19px] text-[var(--text-muted)]">{t(key('empty'))}</p>}
            {messages?.map((message) => {
              const mine = message.from === 'person'
              const ask = askOf(message, asks)
              const asker = questionFrom(message, members.map((role) => role.id))
              const reported = meetingOf(message, meetings)
              const run = runOf(message, playbooks.runs)
              return (
                <article key={message.id} className={`flex min-w-0 shrink-0 gap-2 ${mine ? 'flex-row-reverse' : ''}`}>
                  {!mine && <Avatar id={message.from} name={name(message.from)} size="sm" />}
                  <div className={`flex min-w-0 flex-col gap-1 ${mine ? 'max-w-[88%] items-end' : 'flex-1 items-start'}`}>
                    <header className="flex max-w-full items-baseline gap-1.5 text-[11px] text-[var(--text-muted)]">
                      <span className="min-w-0 truncate">
                        <span className="font-semibold text-[var(--text-secondary)]">{name(message.from)}</span> → {receivers(message)}
                      </span>
                      {message.kind !== 'message' && <span className="shrink-0 rounded-full border border-[var(--border-soft)] px-1.5">{t(key(`kind.${message.kind}`))}</span>}
                      <time className="shrink-0">{time.format(message.at * 1000)}</time>
                    </header>
                    <div className={`max-w-full break-words rounded-xl px-3 py-2 text-[12.5px] leading-[19px] text-[var(--text-primary)] ${mine ? 'rounded-tr-sm bg-[var(--accent-primary)]/12' : 'rounded-tl-sm bg-[var(--surface-muted)]'}`}>
                      {mine ? <p className="m-0 whitespace-pre-wrap">{message.body}</p> : <MarkdownView className="!text-[12.5px] !leading-[19px]">{message.body}</MarkdownView>}
                    </div>
                    {ask && askControls(ask)}
                    {reported && (
                      <button
                        type="button"
                        onClick={() => {
                          setMeetingId(reported.id)
                          setView('meetings')
                        }}
                        className="cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-0.5 text-[11.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                      >
                        {t('pages.teams.meetings.see')}
                      </button>
                    )}
                    {run && (
                      <div className="flex flex-col gap-1.5">
                        {/* Only the notice that the run waits now gets the answer: an older one is history. */}
                        {run.waiting && message.body.includes(`\`${run.waiting.step}\``) && message.kind === 'question' && (
                          <RunAnswerControls run={run} playbook={playbooks.playbooks?.find((book) => book.id === run.playbook)} onAnswer={(given) => playbooks.answer(run.id, given)} />
                        )}
                        <button
                          type="button"
                          onClick={() => {
                            setRunId(run.id)
                            setView('playbooks')
                          }}
                          className="cursor-pointer self-start rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-0.5 text-[11.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                        >
                          {t('pages.teams.playbooks.see')}
                        </button>
                      </div>
                    )}
                    {asker && writable && (
                      <button
                        type="button"
                        onClick={() => {
                          setChosen(asker)
                          composer.current?.focus()
                        }}
                        className="cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-0.5 text-[11.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
                      >
                        {t(key('reply'), { name: name(asker) })}
                      </button>
                    )}
                    {ask && answerProblem?.id === ask.id && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{answerProblem.text}</p>}
                  </div>
                </article>
              )
            })}
            <div ref={end} />
          </div>
          <div className="flex shrink-0 flex-col gap-1.5 border-t border-[var(--border-soft)] p-2.5">
            {!writable && <p className="m-0 text-[12px] text-[var(--text-muted)]">{t(key('needsProject'))}</p>}
            {problem && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
            <div role="radiogroup" aria-label={t(key('to'))} className="flex max-h-[64px] flex-wrap items-center gap-1 overflow-y-auto">
              <span className="mr-0.5 text-[11.5px] text-[var(--text-muted)]">{t(key('to'))}</span>
              {members.map((role) => recipient(role.id, role.name))}
              {recipient(EVERYONE, t(key('everyone')))}
            </div>
            <div className="flex items-end gap-1.5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-muted)] p-1.5 focus-within:border-[var(--accent-primary)]">
              <textarea
                ref={composer}
                rows={2}
                className="max-h-[160px] min-h-[40px] min-w-0 flex-1 resize-none border-0 bg-transparent px-1.5 py-1 text-[13px] leading-[19px] text-[var(--text-primary)] outline-none [field-sizing:content]"
                placeholder={t(key('placeholder'))}
                aria-label={t(key('placeholder'))}
                value={body}
                disabled={!writable}
                onChange={(event) => setBody(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
                    event.preventDefault()
                    void submit()
                  }
                }}
              />
              <button
                type="button"
                disabled={!ready}
                onClick={() => void submit()}
                title={t(key('send'))}
                aria-label={t(key('send'))}
                className="flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border-0 bg-[var(--accent-primary)] text-app-on-primary hover:opacity-90 disabled:cursor-default disabled:opacity-40"
              >
                <Send size={15} />
              </button>
            </div>
          </div>
        </>
      )}
    </aside>
  )
}
