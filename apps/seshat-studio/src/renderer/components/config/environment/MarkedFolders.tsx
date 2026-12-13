import { SettingsCard } from '../../settings/kit'
import { useTranslation } from 'react-i18next'

// Windows alone marks files: elsewhere a prepared folder changes nothing of how a program starts.
const ON_WINDOWS = typeof navigator !== 'undefined' && /Windows/.test(navigator.userAgent)

/**
 * The folders the sandbox has written to: opened to its commands, with the files that run later held. Switching the
 * sandbox off takes it all back; one listed while it is off is being taken back, or could not be.
 */
export function MarkedFolders({ paths, on }: { paths: string[]; on: boolean }) {
  const { t } = useTranslation('config')
  if (paths.length === 0) return null
  return (
    <SettingsCard title={t('environment.markedFolders.preparedForCommands')}>
      <p className="m-0 px-4 py-3 text-[12px] leading-relaxed text-[var(--text-muted)]">
        {on ? t('environment.markedFolders.openToCommands') : t('environment.markedFolders.beingTakenBack')}
        {on && ON_WINDOWS ? ` ${t('environment.markedFolders.programsMadeSince')}` : ''}
      </p>
      <div className="max-h-[240px] overflow-y-auto pb-1">
        {paths.map((path) => (
          <div key={path} className="px-4 py-1.5">
            <span className="block truncate font-mono text-[11px] text-[var(--text-muted)]" title={path}>
              {path}
            </span>
          </div>
        ))}
      </div>
    </SettingsCard>
  )
}
