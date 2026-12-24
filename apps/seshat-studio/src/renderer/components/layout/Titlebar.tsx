import { useRef, type CSSProperties, type ReactNode } from 'react'
import { Home, Left, Right } from '@icon-park/react'
import { SeshatLogo } from '@renderer/components/brand/SeshatLogo'
import { WindowCloseIcon, WindowMaximizeIcon, WindowMinimizeIcon } from '@renderer/components/ui/WindowControlIcon'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'
import { SYSTEM_BUTTONS, SYSTEM_BUTTONS_WIDTH, useSystemButtons } from './useSystemButtons'
import { edition } from '@renderer/lib/edition'

type Props = {
  left?: ReactNode
  // Renders right after the Home/Back/Forward group - for controls that
  // only make sense alongside navigation (e.g. the active conversation's
  // panel toggles), as opposed to `left`, which renders before it.
  afterNav?: ReactNode
  center?: ReactNode
  right?: ReactNode
  // Navigation is optional so the auth screens can render a bare titlebar.
  onHome?: () => void
  onBack?: () => void
  onForward?: () => void
  // No background and no line under it, for screens that draw behind the title bar.
  bare?: boolean
}

const dragStyle = { WebkitAppRegion: 'drag' } as CSSProperties & { WebkitAppRegion: string }
const noDragStyle = { WebkitAppRegion: 'no-drag' } as CSSProperties & { WebkitAppRegion: string }

const navButtonClass = 'flex h-7 w-[26px] cursor-pointer items-center justify-center rounded-[5px] border-0 bg-transparent text-[var(--text-muted)] transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'
const systemButtonClass = 'flex h-[34px] w-[42px] cursor-pointer items-center justify-center border-0 bg-transparent text-[var(--text-secondary)] transition-colors duration-150 hover:bg-[var(--surface-hover)]'

// The app draws its own title bar, so every screen needs its own drag region and room for minimize / maximize / close, which
// Windows draws over it and the page draws elsewhere.
export function Titlebar({ left, afterNav, center = edition.name, right, onHome, onBack, onForward, bare = false }: Props) {
  const { t } = useTranslation('shell')
  const bar = useRef<HTMLDivElement>(null)
  useSystemButtons(bar)
  const hasNavigation = Boolean(onHome || onBack || onForward)

  return (
    <div
      ref={bar}
      className={`relative z-[50] flex h-[34px] shrink-0 items-center justify-between pl-2 ${SYSTEM_BUTTONS ? 'text-[var(--text-secondary)]' : 'pr-2'} ${bare ? 'bg-transparent' : 'border-b border-[var(--border-soft)] bg-[var(--surface-root)]'}`}
      style={dragStyle}
    >
      <div className="flex items-center gap-1" style={noDragStyle}>
        {left}
        {hasNavigation && (
          <div className="flex items-center gap-0.5" aria-label={t('layout.titlebar.navigation')}>
            <button className={navButtonClass} onClick={onHome} aria-label={t('layout.titlebar.home')} type="button"><Home size={14} /></button>
            <button className={navButtonClass} onClick={onBack} aria-label={t('layout.titlebar.back')} type="button"><Left size={14} /></button>
            <button className={navButtonClass} onClick={onForward} aria-label={t('layout.titlebar.forward')} type="button"><Right size={14} /></button>
          </div>
        )}
        {afterNav}
      </div>

      {center && (
        <div className="pointer-events-none absolute left-1/2 flex -translate-x-1/2 items-center gap-1.5 text-[11px] font-semibold tracking-[0.02em] text-[var(--text-muted)]">
          <SeshatLogo size={14} />
          <span>{center}</span>
        </div>
      )}

      <div className="flex items-center gap-1" style={noDragStyle}>
        {right && <div className="flex items-center">{right}</div>}
        {SYSTEM_BUTTONS ? (
          <div className="h-[34px] shrink-0" style={{ width: SYSTEM_BUTTONS_WIDTH }} aria-hidden="true" />
        ) : (
          <>
            <button className={systemButtonClass} onClick={() => void native?.window.minimize()} aria-label={t('layout.titlebar.minimize')} type="button">
              <WindowMinimizeIcon />
            </button>
            <button className={systemButtonClass} onClick={() => void native?.window.maximize()} aria-label={t('layout.titlebar.maximizeOrRestore')} type="button">
              <WindowMaximizeIcon />
            </button>
            <button className={`${systemButtonClass} hover:bg-[var(--accent-danger)] hover:text-white`} onClick={() => void native?.window.close()} aria-label={t('layout.titlebar.close')} type="button">
              <WindowCloseIcon />
            </button>
          </>
        )}
      </div>
    </div>
  )
}
