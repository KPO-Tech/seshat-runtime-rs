import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { useMemoryRequests } from '@renderer/stores/memoryRequests'
import { useUIStore } from '@renderer/stores/ui'
import { edition } from '@renderer/lib/edition'
import { AnalyticsPrivacyCard } from './AnalyticsPrivacyCard'
import { ActionButton, Notice, SettingRow, SettingsCard, SettingsPage, StatusBadge } from './kit'

const UNAVAILABLE = ['settings:dataControls.clearCache', 'settings:dataControls.deleteConversations', 'settings:dataControls.clearConnectors']

/** How long the second click of "delete all memories" is waited for before the button goes back. */
const CONFIRM_MS = 6_000

export function DataControlsSettings() {
  const { t } = useTranslation('settings')
  const approvalCount = useUIStore((s) => Object.keys(s.rememberedApprovals).length)
  const clearAllApprovals = useUIStore((s) => s.clearAllApprovals)
  const [justCleared, setJustCleared] = useState(false)
  const [memoryCount, setMemoryCount] = useState<number | null>(null)
  const [confirming, setConfirming] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleted, setDeleted] = useState<number | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    api.get<{ count: number }>('/memories')
      .then((data) => setMemoryCount(data.count))
      .catch(() => setMemoryCount(null))
  }, [])

  // The second click must come soon after the first; otherwise the button asks again.
  useEffect(() => {
    if (!confirming) return
    const timer = setTimeout(() => setConfirming(false), CONFIRM_MS)
    return () => clearTimeout(timer)
  }, [confirming])

  function handleClearApprovals() {
    clearAllApprovals()
    setJustCleared(true)
    setTimeout(() => setJustCleared(false), 2000)
  }

  async function handleDeleteMemories() {
    if (!confirming) {
      setConfirming(true)
      return
    }
    setConfirming(false)
    setDeleting(true)
    setError(null)
    try {
      const result = await api.delete<{ deleted: number }>('/memories', { confirm: 'delete all' })
      setDeleted(result.deleted)
      setMemoryCount(0)
      void useMemoryRequests.getState().loadPending()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('dataControls.memoriesFailed'))
    } finally {
      setDeleting(false)
    }
  }

  return (
    <SettingsPage id="data-controls">
      {error && <Notice tone="error">{error}</Notice>}
      {deleted !== null && <Notice tone="ok">{t('dataControls.memoriesDeleted', { count: deleted })}</Notice>}

      {edition.id === 'analytics' && <AnalyticsPrivacyCard />}

      <SettingsCard>
        <SettingRow title={t('dataControls.approvals')} hint={approvalCount > 0 ? t('dataControls.approvalsHint', { count: approvalCount }) : t('dataControls.approvalsNone')}>
          <ActionButton type="button" onClick={handleClearApprovals} disabled={approvalCount === 0}>
            {justCleared ? t('dataControls.cleared') : t('dataControls.clearAll')}
          </ActionButton>
        </SettingRow>
        <SettingRow
          title={t('dataControls.memories')}
          hint={memoryCount ? t('dataControls.memoriesHint', { count: memoryCount }) : t('dataControls.memoriesNone')}
        >
          <ActionButton type="button" tone="danger" onClick={() => void handleDeleteMemories()} disabled={deleting || !memoryCount}>
            {confirming ? t('dataControls.memoriesConfirm', { count: memoryCount ?? 0 }) : t('dataControls.memoriesDelete')}
          </ActionButton>
        </SettingRow>
      </SettingsCard>

      <SettingsCard title={t('dataControls.comingLater')}>
        {UNAVAILABLE.map((title) => (
          <SettingRow key={title} title={t(title)}>
            <StatusBadge tone="muted">{t('dataControls.notAvailable')}</StatusBadge>
          </SettingRow>
        ))}
      </SettingsCard>
    </SettingsPage>
  )
}
