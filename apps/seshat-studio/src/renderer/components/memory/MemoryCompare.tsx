import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ActionButton } from '@renderer/components/settings/kit'
import { diffWords, type DiffPart } from '@renderer/lib/wordDiff'
import { useMemoryRequests, type MemoryChange } from '@renderer/stores/memoryRequests'

// A memory to confirm beside the one it would replace (14.18d2b), the words that change marked, with the two choices.
// The conversation's card and the Memories page show the same.

/** Text whose changed parts are marked: struck out in red for what goes, green for what comes. */
export function DiffText({ parts, tone }: { parts: DiffPart[]; tone: 'old' | 'new' }) {
  const mark =
    tone === 'old'
      ? 'rounded-[3px] bg-[var(--accent-danger)]/15 line-through decoration-[var(--accent-danger)]/60'
      : 'rounded-[3px] bg-[var(--accent-success)]/18'
  return (
    <>
      {parts.map((part, index) => (
        <span key={index} className={part.changed ? mark : undefined}>
          {part.text}
        </span>
      ))}
    </>
  )
}

function Side({ title, parts, tone }: { title: string; parts: DiffPart[]; tone: 'old' | 'new' }) {
  return (
    <div className="min-w-0 flex-1 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] p-3">
      <div className="mb-1.5 text-[10.5px] font-bold uppercase tracking-wide text-[var(--text-muted)]">{title}</div>
      <p className="m-0 whitespace-pre-wrap break-words text-[13px] leading-relaxed text-[var(--text-primary)]">
        <DiffText parts={parts} tone={tone} />
      </p>
    </div>
  )
}

/** The old memory and the new one side by side; with `ask` off it only shows (a replacement already made). */
export function MemoryCompare({ change, ask = true }: { change: MemoryChange; ask?: boolean }) {
  const { t } = useTranslation('settings')
  const resolve = useMemoryRequests((state) => state.resolve)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const diff = diffWords(change.old?.value ?? '', change.new.value)

  async function choose(keep: 'new' | 'old') {
    if (busy) return
    setBusy(true)
    setFailed(false)
    try {
      await resolve(change.new.id, keep)
    } catch {
      setFailed(true)
      setBusy(false)
    }
  }

  return (
    <div className="grid gap-2.5">
      <div className="flex flex-col gap-2 sm:flex-row">
        {change.old && <Side title={t('memories.confirm.old')} parts={diff.before} tone="old" />}
        <Side title={t('memories.confirm.new')} parts={change.old ? diff.after : [{ text: change.new.value, changed: false }]} tone="new" />
      </div>
      {ask && (
        <div className="flex flex-wrap items-center justify-end gap-2">
          {failed && <span className="mr-auto text-[12px] text-[var(--accent-danger)]">{t('memories.confirm.failed')}</span>}
          <ActionButton type="button" onClick={() => void choose('old')} disabled={busy}>
            {t('memories.confirm.keepOld')}
          </ActionButton>
          <ActionButton type="button" tone="primary" onClick={() => void choose('new')} disabled={busy}>
            {t('memories.confirm.keepNew')}
          </ActionButton>
        </div>
      )}
    </div>
  )
}
