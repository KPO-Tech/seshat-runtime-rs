import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { ActionButton, SettingsCard } from '../../settings/kit'

type AllowedPlace = { path: string; write: boolean }

/**
 * The places outside a conversation's folder that were allowed for good ("Always for this folder" on the card of a
 * place). Taking one off asks again the next time; a conversation that already holds it keeps it until it ends.
 */
export function AllowedPlaces() {
  const { t } = useTranslation('config')
  const [places, setPlaces] = useState<AllowedPlace[]>([])
  const [busy, setBusy] = useState(false)

  const load = useCallback(() => {
    api
      .get<{ places: AllowedPlace[] }>('/settings/allowed-places')
      .then((answer) => setPlaces(answer.places))
      .catch(() => setPlaces([]))
  }, [])
  useEffect(load, [load])

  async function forget(path: string) {
    setBusy(true)
    try {
      await api.delete(`/settings/allowed-places?path=${encodeURIComponent(path)}`)
    } finally {
      setBusy(false)
      load()
    }
  }

  if (places.length === 0) return null
  return (
    <SettingsCard title={t('environment.allowedPlaces.allowedForGood')}>
      <p className="m-0 px-4 py-3 text-[12px] leading-relaxed text-[var(--text-muted)]">{t('environment.allowedPlaces.hint')}</p>
      {places.map((place) => (
        <div key={place.path} className="flex items-center justify-between gap-3 px-4 py-2">
          <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-[var(--text-muted)]" title={place.path}>
            {place.path}
          </span>
          <span className="shrink-0 text-[11px] text-[var(--text-muted)]">
            {place.write ? t('environment.allowedPlaces.readAndChange') : t('environment.allowedPlaces.read')}
          </span>
          <ActionButton type="button" onClick={() => void forget(place.path)} disabled={busy}>
            {t('environment.allowedPlaces.takeBack')}
          </ActionButton>
        </div>
      ))}
    </SettingsCard>
  )
}
