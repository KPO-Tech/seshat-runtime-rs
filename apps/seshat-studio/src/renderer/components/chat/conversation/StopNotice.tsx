import { Attention } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { offersContinue, type NotableStop } from './stopReason'

/** The line shown while a turn runs on the host that this page does not stream (it left and came back): with a way to stop it. */
export function BackgroundNotice({ onStop }: { onStop: () => void }) {
  const { t } = useTranslation('chat')
  return (
    <div role="status" className="mx-auto mb-2 flex w-full max-w-[760px] items-center gap-2.5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 py-2.5 text-[13px] text-[var(--text-secondary)]">
      <span className="size-3.5 shrink-0 animate-spin rounded-full border-2 border-[var(--border-strong)] border-t-[var(--accent-primary)]" />
      <span className="min-w-0 flex-1">{t('chat.conversation.stopNotice.background')}</span>
      <button type="button" onClick={onStop} className="shrink-0 cursor-pointer rounded-lg border border-[var(--border-soft)] bg-transparent px-3 py-1 text-[12.5px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
        {t('chat.conversation.stopNotice.stop')}
      </button>
    </div>
  )
}

/** The line shown when the first model failed and the turn went on with the fallback model: which one answers. */
export function FallbackNotice({ model }: { model: string }) {
  const { t } = useTranslation('chat')
  return (
    <div role="status" className="mx-auto mb-2 flex w-full max-w-[760px] items-center gap-2.5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 py-2.5 text-[13px] text-[var(--text-secondary)]">
      <span className="shrink-0 text-[var(--accent-warning)]"><Attention theme="outline" size={16} /></span>
      <span className="min-w-0 flex-1">{t('chat.conversation.stopNotice.fellBack', { model })}</span>
    </div>
  )
}

/** The line under the answer when a turn ended on a limit: what stopped it, and a button to carry on from there. */
export function StopNotice({ reason, onContinue }: { reason: NotableStop; onContinue: () => void }) {
  const { t } = useTranslation('chat')
  return (
    <div role="status" className="mx-auto mb-2 flex w-full max-w-[760px] items-center gap-2.5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 py-2.5 text-[13px] text-[var(--text-secondary)]">
      <span className="shrink-0 text-[var(--accent-warning)]"><Attention theme="outline" size={16} /></span>
      <span className="min-w-0 flex-1">{t(`chat.conversation.stopNotice.${reason}`)}</span>
      {offersContinue(reason) && (
        <button type="button" onClick={onContinue} className="shrink-0 cursor-pointer rounded-lg border border-[var(--border-soft)] bg-transparent px-3 py-1 text-[12.5px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
          {t('chat.conversation.stopNotice.continue')}
        </button>
      )}
    </div>
  )
}
