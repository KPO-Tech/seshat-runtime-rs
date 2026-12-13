import { useState } from 'react'
import { ArrowDown, ArrowUp, Delete, Edit, PlayOne, Plus } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { plainId, playbookProblems, stepLabel, type Playbook, type PlaybookRun, type PlaybookStep, type RunAnswer } from '@renderer/lib/playbooks'
import type { Role } from '@renderer/lib/roles'
import { field, iconButton } from './look'

const key = (word: string) => `pages.teams.playbooks.${word}`
const smallButton =
  'cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-0.5 text-[11.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-50'
const mainButton =
  'cursor-pointer rounded-md border border-[var(--accent-primary)] bg-[var(--accent-primary)] px-2.5 py-0.5 text-[11.5px] text-app-on-primary hover:opacity-90 disabled:cursor-default disabled:opacity-50'

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

/** The answer to what a waiting run asks, where the person reads it: the run's page and the journal. */
export function RunAnswerControls({ run, playbook, onAnswer }: { run: PlaybookRun; playbook?: Playbook; onAnswer: (given: RunAnswer) => Promise<void> }) {
  const { t } = useTranslation('shell')
  const [busy, setBusy] = useState(false)
  const [sending, setSending] = useState(false)
  const [why, setWhy] = useState('')
  const [problem, setProblem] = useState<string | null>(null)
  const waiting = run.waiting
  if (run.state !== 'waiting' || !waiting) return null
  const gate = playbook?.steps.find((step) => step.id === waiting.step)
  const goesBack = gate?.kind === 'gate' && Boolean(gate.back_to)

  const give = async (given: RunAnswer) => {
    setBusy(true)
    setProblem(null)
    try {
      await onAnswer(given)
      setSending(false)
      setWhy('')
    } catch (err) {
      setProblem(message(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="flex flex-col gap-1.5">
      {waiting.uncertain ? (
        <div className="flex flex-wrap items-center gap-1.5">
          <button type="button" disabled={busy} className={mainButton} onClick={() => void give({ answer: 'redo' })}>
            {t(key('redo'))}
          </button>
          <button type="button" disabled={busy} className={smallButton} onClick={() => void give({ answer: 'skip' })}>
            {t(key('skip'))}
          </button>
        </div>
      ) : sending ? (
        <div className="flex flex-col gap-1.5">
          <textarea
            rows={2}
            autoFocus
            className={`${field} resize-none`}
            placeholder={t(key('why'))}
            aria-label={t(key('why'))}
            value={why}
            onChange={(event) => setWhy(event.target.value)}
          />
          <div className="flex items-center gap-1.5">
            <button type="button" disabled={busy || !why.trim()} className={mainButton} onClick={() => void give({ answer: 'reject', feedback: why.trim() })}>
              {goesBack ? t(key('sendBack')) : t(key('refuse'))}
            </button>
            <button type="button" disabled={busy} className={smallButton} onClick={() => setSending(false)}>
              {t(key('cancel'))}
            </button>
          </div>
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-1.5">
          <button type="button" disabled={busy} className={mainButton} onClick={() => void give({ answer: 'approve' })}>
            {t(key('approve'))}
          </button>
          <button type="button" disabled={busy} className={smallButton} onClick={() => setSending(true)}>
            {goesBack ? t(key('sendBack')) : t(key('refuse'))}
          </button>
        </div>
      )}
      {problem && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
    </div>
  )
}

type Props = {
  playbooks: Playbook[] | null
  runs: PlaybookRun[]
  unread: string | null
  roles: Role[]
  name: (id: string) => string
  /** Whether a run can be started: the team needs a project for its members to work in. */
  writable: boolean
  openRunId: string | null
  onOpenRun: (id: string | null) => void
  onSave: (playbook: Playbook) => Promise<void>
  onRemove: (id: string) => Promise<void>
  onStart: (id: string, request: string) => Promise<string>
  onAnswer: (run: string, given: RunAnswer) => Promise<void>
  onStop: (run: string) => Promise<void>
}

/** The team's playbooks (29.6a): each with its runs, made and changed as a list of steps, run on a request, followed and answered. */
export function TeamPlaybooks(props: Props) {
  const { t } = useTranslation('shell')
  const { playbooks, runs, unread, roles, name, writable, openRunId, onOpenRun, onSave, onRemove, onStart, onAnswer, onStop } = props
  const [editing, setEditing] = useState<{ playbook: Playbook; isNew: boolean } | null>(null)
  const [starting, setStarting] = useState<string | null>(null)
  const [request, setRequest] = useState('')
  const [confirming, setConfirming] = useState<string | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const members = roles.filter((role) => role.enabled)

  const act = async (work: () => Promise<void>) => {
    setBusy(true)
    setProblem(null)
    try {
      await work()
    } catch (err) {
      setProblem(message(err))
    } finally {
      setBusy(false)
    }
  }

  if (editing) {
    return (
      <PlaybookEditor
        initial={editing.playbook}
        isNew={editing.isNew}
        taken={(playbooks ?? []).map((playbook) => playbook.id)}
        members={members}
        onCancel={() => setEditing(null)}
        onSave={async (playbook) => {
          await onSave(playbook)
          setEditing(null)
        }}
      />
    )
  }

  const fresh = (): Playbook => ({
    id: '',
    name: '',
    description: '',
    steps: members[0] ? [{ id: plainId(members[0].id), kind: 'role', role: members[0].id, instruction: '' }] : [],
  })

  return (
    <>
      {unread && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{unread}</p>}
      {problem && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
      {playbooks?.length === 0 && <p className="m-0 text-center text-[12.5px] leading-[19px] text-[var(--text-muted)]">{t(key('empty'))}</p>}
      {playbooks?.map((playbook) => {
        const mine = runs.filter((run) => run.playbook === playbook.id).reverse()
        return (
          <article key={playbook.id} className="flex shrink-0 flex-col gap-2 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-muted)] px-3 py-2">
            <div className="flex items-center gap-1">
              <div className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-[12.5px] font-semibold text-[var(--text-primary)]">{playbook.name}</span>
                <span className="truncate text-[11px] text-[var(--text-muted)]">
                  {playbook.steps.map((step) => (step.kind === 'role' ? name(step.role) : t(key('gate')))).join(' → ')}
                </span>
              </div>
              <button type="button" className={iconButton} title={t(key('run'))} aria-label={t(key('run'))} disabled={!writable} onClick={() => setStarting(starting === playbook.id ? null : playbook.id)}>
                <PlayOne size={15} />
              </button>
              <button type="button" className={iconButton} title={t(key('edit'))} aria-label={t(key('edit'))} onClick={() => setEditing({ playbook, isNew: false })}>
                <Edit size={15} />
              </button>
              <button
                type="button"
                className={iconButton}
                title={confirming === playbook.id ? t(key('confirmDelete')) : t(key('delete'))}
                aria-label={confirming === playbook.id ? t(key('confirmDelete')) : t(key('delete'))}
                onClick={() => {
                  if (confirming !== playbook.id) return setConfirming(playbook.id)
                  setConfirming(null)
                  void act(() => onRemove(playbook.id))
                }}
              >
                <Delete size={15} className={confirming === playbook.id ? 'text-[var(--accent-danger)]' : ''} />
              </button>
            </div>
            {playbook.description && <p className="m-0 text-[12px] leading-[18px] text-[var(--text-secondary)]">{playbook.description}</p>}
            {starting === playbook.id && (
              <div className="flex flex-col gap-1.5">
                <textarea
                  rows={2}
                  autoFocus
                  className={`${field} resize-none`}
                  placeholder={t(key('request'))}
                  aria-label={t(key('request'))}
                  value={request}
                  onChange={(event) => setRequest(event.target.value)}
                />
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    disabled={busy || !request.trim()}
                    className={mainButton}
                    onClick={() =>
                      void act(async () => {
                        const id = await onStart(playbook.id, request.trim())
                        setStarting(null)
                        setRequest('')
                        onOpenRun(id)
                      })
                    }
                  >
                    {t(key('start'))}
                  </button>
                  <button type="button" className={smallButton} onClick={() => setStarting(null)}>
                    {t(key('cancel'))}
                  </button>
                </div>
              </div>
            )}
            {mine.map((run) => (
              <RunView
                key={run.id}
                run={run}
                playbook={playbook}
                name={name}
                open={run.id === openRunId}
                onToggle={() => onOpenRun(run.id === openRunId ? null : run.id)}
                onAnswer={(given) => onAnswer(run.id, given)}
                onStop={() => act(() => onStop(run.id))}
              />
            ))}
          </article>
        )
      })}
      {playbooks && (
        <button type="button" className={`${smallButton} flex items-center gap-1 self-start`} disabled={members.length === 0} onClick={() => setEditing({ playbook: fresh(), isNew: true })}>
          <Plus size={13} /> {t(key('new'))}
        </button>
      )}
    </>
  )
}

/** One run: a line, and opened, each step in order with what it produced, where it stands, and what it asks. */
function RunView({
  run,
  playbook,
  name,
  open,
  onToggle,
  onAnswer,
  onStop,
}: {
  run: PlaybookRun
  playbook: Playbook
  name: (id: string) => string
  open: boolean
  onToggle: () => void
  onAnswer: (given: RunAnswer) => Promise<void>
  onStop: () => Promise<void>
}) {
  const { t, i18n } = useTranslation('shell')
  const time = new Intl.DateTimeFormat(i18n.language, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })
  const live = run.state === 'running' || run.state === 'waiting'
  return (
    <section className="flex flex-col rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)]">
      <button type="button" aria-expanded={open} onClick={onToggle} className="flex w-full cursor-pointer items-center gap-1.5 rounded-lg border-0 bg-transparent px-2.5 py-1.5 text-left hover:bg-[var(--surface-hover)]">
        <span className={`shrink-0 rounded-full border px-1.5 text-[11px] ${live ? 'border-[var(--accent-primary)] text-[var(--accent-text)]' : 'border-[var(--border-soft)] text-[var(--text-muted)]'}`}>{t(key(`state.${run.state}`))}</span>
        <span className="min-w-0 flex-1 truncate text-[12px] text-[var(--text-primary)]">{run.request}</span>
        <time className="shrink-0 text-[11px] text-[var(--text-muted)]">{time.format(run.started_at * 1000)}</time>
      </button>
      {open && (
        <div className="flex flex-col gap-2 border-t border-[var(--border-soft)] px-2.5 py-2 text-[12.5px] leading-[19px] text-[var(--text-primary)]">
          {run.outputs.map((output, index) => (
            <div key={`${output.step}-${output.round}-${index}`} className="flex flex-col gap-0.5">
              <span className="text-[11px] font-semibold text-[var(--text-secondary)]">
                {stepLabel(playbook, output.step, name)}
                {output.round > 1 && ` · ${t(key('round'), { count: output.round })}`}
              </span>
              <MarkdownView className="!text-[12.5px] !leading-[19px]">{output.text}</MarkdownView>
            </div>
          ))}
          {run.state === 'running' && <p className="m-0 text-[12px] text-[var(--text-muted)]">{t(key('working'))}</p>}
          {run.waiting && (
            <div className="flex flex-col gap-1 rounded-lg bg-[var(--accent-primary)]/10 px-2.5 py-1.5">
              <span className="text-[11px] font-semibold text-[var(--accent-text)]">{stepLabel(playbook, run.waiting.step, name)}</span>
              <p className="m-0 whitespace-pre-wrap">{run.waiting.question}</p>
              <RunAnswerControls run={run} playbook={playbook} onAnswer={onAnswer} />
            </div>
          )}
          {run.note && <p className="m-0 text-[12px] text-[var(--text-muted)]">{run.note}</p>}
          {live && (
            <button type="button" className={`${smallButton} self-start`} onClick={() => void onStop()}>
              {t(key('stop'))}
            </button>
          )}
        </div>
      )}
    </section>
  )
}

/** A playbook made or changed as a list of steps in order. */
function PlaybookEditor({
  initial,
  isNew,
  taken,
  members,
  onCancel,
  onSave,
}: {
  initial: Playbook
  isNew: boolean
  taken: string[]
  members: Role[]
  onCancel: () => void
  onSave: (playbook: Playbook) => Promise<void>
}) {
  const { t } = useTranslation('shell')
  const [draft, setDraft] = useState<Playbook>(initial)
  const [busy, setBusy] = useState(false)
  const [refused, setRefused] = useState<string | null>(null)
  const playbook: Playbook = isNew ? { ...draft, id: plainId(draft.name || 'playbook', taken) } : draft
  const problems = playbookProblems(playbook, members.map((role) => role.id))
  const ids = draft.steps.map((step) => step.id)

  const change = (at: number, step: PlaybookStep) => setDraft({ ...draft, steps: draft.steps.map((held, index) => (index === at ? step : held)) })
  // A step's id follows its role while it is the one made from it, and a gate that sent back to it follows too.
  const choose = (at: number, step: Extract<PlaybookStep, { kind: 'role' }>, role: string) => {
    const others = ids.filter((_, index) => index !== at)
    const id = step.id === plainId(step.role, others) ? plainId(role, others) : step.id
    setDraft({
      ...draft,
      steps: draft.steps.map((held, index) => {
        if (index === at) return { ...step, role, id }
        return held.kind === 'gate' && held.back_to === step.id ? { ...held, back_to: id } : held
      }),
    })
  }
  const move = (at: number, by: number) => {
    const steps = [...draft.steps]
    const [step] = steps.splice(at, 1)
    steps.splice(at + by, 0, step)
    setDraft({ ...draft, steps })
  }
  const add = (kind: PlaybookStep['kind']) => {
    const first = members[0]?.id ?? ''
    const step: PlaybookStep =
      kind === 'role'
        ? { id: plainId(first, ids), kind: 'role', role: first, instruction: '' }
        : { id: plainId(t(key('gate')), ids), kind: 'gate', question: '', back_to: draft.steps.at(-1)?.id ?? null }
    setDraft({ ...draft, steps: [...draft.steps, step] })
  }

  return (
    <div className="flex flex-col gap-2.5">
      <input className={field} placeholder={t(key('name'))} aria-label={t(key('name'))} value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} />
      <textarea
        rows={2}
        className={`${field} resize-none`}
        placeholder={t(key('description'))}
        aria-label={t(key('description'))}
        value={draft.description ?? ''}
        onChange={(event) => setDraft({ ...draft, description: event.target.value })}
      />
      <ol className="m-0 flex list-none flex-col gap-2 p-0">
        {draft.steps.map((step, at) => (
          <li key={step.id} className="flex flex-col gap-1.5 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-muted)] px-2.5 py-2">
            <div className="flex items-center gap-1">
              <span className="min-w-0 flex-1 truncate text-[11px] font-semibold text-[var(--text-secondary)]">
                {at + 1}. {step.kind === 'role' ? t(key('roleStep')) : t(key('gate'))} · <code>{step.id}</code>
              </span>
              <button type="button" className={iconButton} title={t(key('up'))} aria-label={t(key('up'))} disabled={at === 0} onClick={() => move(at, -1)}>
                <ArrowUp size={13} />
              </button>
              <button type="button" className={iconButton} title={t(key('down'))} aria-label={t(key('down'))} disabled={at === draft.steps.length - 1} onClick={() => move(at, 1)}>
                <ArrowDown size={13} />
              </button>
              <button
                type="button"
                className={iconButton}
                title={t(key('removeStep'))}
                aria-label={t(key('removeStep'))}
                onClick={() => setDraft({ ...draft, steps: draft.steps.filter((_, index) => index !== at) })}
              >
                <Delete size={13} />
              </button>
            </div>
            {step.kind === 'role' ? (
              <>
                <select className={field} aria-label={t(key('role'))} value={step.role} onChange={(event) => choose(at, step, event.target.value)}>
                  {members.map((role) => (
                    <option key={role.id} value={role.id}>
                      {role.name}
                    </option>
                  ))}
                </select>
                <textarea
                  rows={3}
                  className={`${field} resize-y`}
                  placeholder={t(key('instruction'))}
                  aria-label={t(key('instruction'))}
                  value={step.instruction}
                  onChange={(event) => change(at, { ...step, instruction: event.target.value })}
                />
                <label className="flex items-center gap-1.5 text-[11.5px] text-[var(--text-secondary)]">
                  <input type="checkbox" checked={Boolean(step.once)} onChange={(event) => change(at, { ...step, once: event.target.checked })} />
                  {t(key('once'))}
                </label>
              </>
            ) : (
              <>
                <textarea
                  rows={2}
                  className={`${field} resize-y`}
                  placeholder={t(key('question'))}
                  aria-label={t(key('question'))}
                  value={step.question}
                  onChange={(event) => change(at, { ...step, question: event.target.value })}
                />
                <label className="flex items-center gap-1.5 text-[11.5px] text-[var(--text-secondary)]">
                  {t(key('backTo'))}
                  <select className={`${field} !w-auto`} value={step.back_to ?? ''} onChange={(event) => change(at, { ...step, back_to: event.target.value || null })}>
                    <option value="">{t(key('ends'))}</option>
                    {ids.slice(0, at).map((id) => (
                      <option key={id} value={id}>
                        {id}
                      </option>
                    ))}
                  </select>
                </label>
              </>
            )}
          </li>
        ))}
      </ol>
      <div className="flex flex-wrap gap-1.5">
        <button type="button" className={`${smallButton} flex items-center gap-1`} disabled={members.length === 0} onClick={() => add('role')}>
          <Plus size={13} /> {t(key('addRole'))}
        </button>
        <button type="button" className={`${smallButton} flex items-center gap-1`} onClick={() => add('gate')}>
          <Plus size={13} /> {t(key('addGate'))}
        </button>
      </div>
      {problems.length > 0 && <p className="m-0 text-[12px] text-[var(--text-muted)]">{problems.map((problem) => t(key(`problem.${problem}`))).join(' ')}</p>}
      {refused && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{refused}</p>}
      <div className="flex items-center gap-1.5">
        <button
          type="button"
          disabled={busy || problems.length > 0}
          className={mainButton}
          onClick={async () => {
            setBusy(true)
            setRefused(null)
            try {
              await onSave(playbook)
            } catch (err) {
              setRefused(message(err))
            } finally {
              setBusy(false)
            }
          }}
        >
          {t(key('save'))}
        </button>
        <button type="button" className={smallButton} onClick={onCancel}>
          {t(key('cancel'))}
        </button>
      </div>
    </div>
  )
}
