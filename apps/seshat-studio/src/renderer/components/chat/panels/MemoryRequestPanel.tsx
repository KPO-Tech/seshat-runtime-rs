import { useTranslation } from 'react-i18next'
import { Brain, Close } from '@icon-park/react'
import { MemoryCompare } from '@renderer/components/memory/MemoryCompare'
import { useMemoryRequests } from '@renderer/stores/memoryRequests'

// What the extraction after the last turn asks or says (14.18d2b), above the input: a memory to confirm beside the one
// it would replace, or the memories it replaced at once. It blocks nothing; a card left unanswered stays on the
// Memories page.

export function MemoryRequestPanel({ sessionId }: { sessionId: string }) {
  const { t } = useTranslation('settings')
  const requests = useMemoryRequests((state) => state.bySession[sessionId])
  const dismissReplaced = useMemoryRequests((state) => state.dismissReplaced)
  if (!requests || (requests.toConfirm.length === 0 && requests.replaced.length === 0)) return null

  return (
    <div className="mx-auto grid w-full max-w-[820px] gap-2 px-4 pb-2">
      {requests.toConfirm.map((change) => (
        <section
          key={change.new.id}
          aria-label={t('memories.confirm.title')}
          className="rounded-xl border border-[var(--accent-primary)]/35 bg-[var(--surface-panel)] p-3.5 shadow-sm"
        >
          <header className="mb-2.5 flex items-start gap-2">
            <Brain theme="outline" size={16} className="mt-0.5 text-[var(--accent-text)]" />
            <div className="min-w-0">
              <div className="text-[13px] font-semibold text-[var(--text-primary)]">{t('memories.confirm.title')}</div>
              <div className="text-[12px] text-[var(--text-muted)]">{t('memories.confirm.hint')}</div>
            </div>
          </header>
          <MemoryCompare change={change} />
        </section>
      ))}
      {requests.replaced.length > 0 && (
        <section aria-label={t('memories.confirm.replacedTitle')} className="rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-3.5">
          <header className="mb-2.5 flex items-start gap-2">
            <Brain theme="outline" size={16} className="mt-0.5 text-[var(--text-muted)]" />
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-semibold text-[var(--text-primary)]">{t('memories.confirm.replacedTitle')}</div>
              <div className="text-[12px] text-[var(--text-muted)]">{t('memories.confirm.replacedHint')}</div>
            </div>
            <button
              type="button"
              aria-label={t('memories.confirm.dismiss')}
              onClick={() => dismissReplaced(sessionId)}
              className="cursor-pointer rounded-md border-0 bg-transparent p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
            >
              <Close theme="outline" size={14} />
            </button>
          </header>
          <div className="grid gap-3">
            {requests.replaced.map((change) => (
              <MemoryCompare key={change.new.id} change={change} ask={false} />
            ))}
          </div>
        </section>
      )}
    </div>
  )
}
