import type { ReactNode } from 'react'
import { Gift, SettingTwo } from '@icon-park/react'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { useSettingsMenu } from '@renderer/hooks/useSettingsMenu'
import { useDialogsStore } from '@renderer/stores/dialogs'
import { OPEN_WHATS_NEW_EVENT } from '@renderer/lib/whatsNew'
import { useTranslation } from 'react-i18next'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

/** The icon set of the rail has no sparkles, so Generative UI draws its own, at the size of every other entry. */
function SparklesIcon({ size = 16 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z" />
      <path d="M20 3v4M22 5h-4M4 17v2M5 18H3" />
    </svg>
  )
}

/**
 * The bottom of the rail: Generative UI, What's new and Settings, one click each, in place of the logo and its menu.
 * A hairline between the rail's entries above and these three, a little narrower than the rail and centred.
 */
export function SidebarFooterMenu() {
  const { t } = useTranslation('shell')
  const { go } = useSettingsMenu()
  const openGenerative = useDialogsStore((state) => state.openGenerative)
  const generativeOpen = useDialogsStore((state) => state.generative)
  const settingsOpen = useDialogsStore((state) => state.section !== null)

  return (
    <div className="flex flex-col items-center px-2 pb-4">
      <div className="my-3 h-px w-[27px] bg-[rgba(255,255,255,0.10)]" aria-hidden="true" />
      <div className="flex flex-col items-center gap-0.5">
        <FooterButton
          icon={<SparklesIcon />}
          label={t('layout.sidebar.sidebarFooterMenu.generativeUi')}
          active={generativeOpen}
          onClick={openGenerative}
        />
        <FooterButton
          icon={<Gift theme="outline" size={16} />}
          label={t('layout.sidebar.sidebarFooterMenu.whatSNew')}
          onClick={() => window.dispatchEvent(new Event(OPEN_WHATS_NEW_EVENT))}
        />
        <FooterButton
          icon={<SettingTwo theme="outline" size={16} />}
          label={t('layout.sidebar.sidebarFooterMenu.settings')}
          active={settingsOpen}
          onClick={() => go('settings')}
        />
      </div>
    </div>
  )
}

/** One entry of the rail: a 36 px square like the ones above, its name in a tooltip, orange only while it is the open one. */
function FooterButton({ icon, label, active, onClick }: { icon: ReactNode; label: string; active?: boolean; onClick: () => void }) {
  return (
    <Tooltip label={label}>
      <button
        type="button"
        onClick={onClick}
        aria-label={label}
        className={cx(
          'group flex size-9 cursor-pointer items-center justify-center rounded-lg border border-transparent bg-transparent transition duration-100 hover:bg-[var(--surface-hover)]',
          active ? 'bg-[var(--surface-panel)] hover:bg-[var(--surface-panel)]' : ''
        )}
      >
        <span className={cx('flex items-center', active ? 'text-[var(--accent-mark)]' : 'text-[var(--text-muted)] group-hover:text-[var(--text-primary)]')}>
          {icon}
        </span>
      </button>
    </Tooltip>
  )
}
