import type { ReactNode } from 'react'
import { ChartHistogram, Code, FileText, Globe } from '@icon-park/react'
import { SeshatLogo } from '@renderer/components/brand/SeshatLogo'
import { useTranslation } from 'react-i18next'
import { edition } from '@renderer/lib/edition'

// Studio's start page (14.17c): the logo, the question, the input in the middle, a few ways to begin under it. The recent
// conversations are the sidebar's, so the page does not repeat them.

/** The logo in a soft glow of the theme's accent, and the question the page asks. */
export function HomeHeader() {
  const { t } = useTranslation('shell')
  return (
    <header className="flex flex-col items-center text-center">
      <div className="home-logo" aria-hidden="true">
        <SeshatLogo size={104} />
      </div>
      <h1 className="home-greeting">
        {t('pages.homeStage.whatAreWe')} <span className="text-[var(--accent-text)]">{t('pages.homeStage.workingOn')}</span>
        {t('pages.homeStage.questionMark')}
      </h1>
    </header>
  )
}

type Start = { id: string; icon: ReactNode }

const ALL_STARTS: Start[] = [
  { id: 'code', icon: <Code theme="outline" size={18} /> },
  { id: 'data', icon: <ChartHistogram theme="outline" size={18} /> },
  { id: 'research', icon: <Globe theme="outline" size={18} /> },
  { id: 'files', icon: <FileText theme="outline" size={18} /> }
]

// Seshat Analytics asks about data and files only (phase 32, A4).
const STARTS = edition.id === 'analytics' ? ALL_STARTS.filter((start) => start.id === 'data' || start.id === 'files') : ALL_STARTS

/**
 * A few ways to begin. Each only fills the input with the beginning of a request, in the person's language, to finish
 * in their own words; nothing starts until they send it.
 */
export function HomeStarts({ onPick }: { onPick: (prompt: string, id: string) => void }) {
  const { t } = useTranslation('shell')
  return (
    <div className="home-starts">
      {STARTS.map((start) => (
        <button key={start.id} type="button" className="home-start" onClick={() => onPick(t(`pages.homeStage.starts.${start.id}.prompt`), start.id)}>
          <span className="home-start-icon">{start.icon}</span>
          <span>{t(`pages.homeStage.starts.${start.id}.label`)}</span>
        </button>
      ))}
    </div>
  )
}

/**
 * Thin lines of the theme's accent drawn low across the page, a still background that only says where the page ends.
 * Made of `currentColor` (the accent), so every theme keeps it; faint, and fading at the sides.
 */
export function HomeWaves() {
  const lines = Array.from({ length: 9 }, (_, i) => i)
  return (
    <svg className="home-waves" viewBox="0 0 1440 320" preserveAspectRatio="none" aria-hidden="true" focusable="false">
      <defs>
        <linearGradient id="home-waves-fade" x1="0" x2="1" y1="0" y2="0">
          <stop offset="0" stopColor="white" stopOpacity="0" />
          <stop offset="0.25" stopColor="white" stopOpacity="1" />
          <stop offset="0.75" stopColor="white" stopOpacity="1" />
          <stop offset="1" stopColor="white" stopOpacity="0" />
        </linearGradient>
        <mask id="home-waves-mask">
          <rect width="1440" height="320" fill="url(#home-waves-fade)" />
        </mask>
      </defs>
      <g mask="url(#home-waves-mask)" fill="none" stroke="currentColor">
        <path className="home-waves-glow" d="M0 210 C 260 120, 520 300, 760 230 S 1180 120, 1440 190" strokeWidth="10" />
        {lines.map((i) => (
          <path
            key={`a${i}`}
            d={`M0 ${200 + i * 7} C 260 ${110 + i * 9}, 520 ${290 - i * 4}, 760 ${222 + i * 5} S 1180 ${112 + i * 8}, 1440 ${182 + i * 6}`}
            strokeWidth="1"
            strokeOpacity={0.55 - i * 0.05}
          />
        ))}
        {lines.slice(0, 6).map((i) => (
          <path
            key={`b${i}`}
            d={`M0 ${270 - i * 6} C 340 ${300 - i * 3}, 640 ${180 + i * 8}, 960 ${250 - i * 4} S 1300 ${300 - i * 6}, 1440 ${240 + i * 5}`}
            strokeWidth="1"
            strokeOpacity={0.35 - i * 0.05}
          />
        ))}
      </g>
    </svg>
  )
}
