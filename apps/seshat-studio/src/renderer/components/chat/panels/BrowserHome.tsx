import { useEffect, useState } from 'react'
import { Search } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { browserAddress } from '@renderer/lib/browserAddress'

/** The places the home offers, as a browser's new tab does: a handful that lead somewhere, not the whole web. */
const TILES = [
  { name: 'GitHub', url: 'https://github.com/' },
  { name: 'Wikipedia', url: 'https://en.wikipedia.org/' },
  { name: 'Hacker News', url: 'https://news.ycombinator.com/' },
  { name: 'MDN', url: 'https://developer.mozilla.org/' }
]

/**
 * What the panel shows before any page: the time, a place to search, and a few sites (asked by the owner, 2026-11-23:
 * a browser's home rather than "just a black screen waiting for a request"). It draws nothing of the page, so the agent's
 * browser is untouched: the first address typed here or in the bar opens a real page on the host.
 */
export function BrowserHome({ search, onOpen }: { search: string; onOpen: (url: string) => void }) {
  const { t, i18n } = useTranslation('chat')
  const locale = i18n.language
  const [now, setNow] = useState(() => new Date())
  const [typed, setTyped] = useState('')

  // The clock is read every half minute: the home stays open while the person waits for the agent.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 30_000)
    return () => window.clearInterval(timer)
  }, [])

  return (
    <div className="flex h-full flex-col items-center justify-center gap-7 overflow-auto px-6 py-10">
      <div className="text-center">
        <p className="m-0 text-[44px] font-light leading-none tracking-tight text-app-text">
          {now.toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' })}
        </p>
        <p className="m-0 mt-2 text-[var(--font-size-xs)] text-app-text-muted first-letter:uppercase">
          {now.toLocaleDateString(locale, { weekday: 'long', day: 'numeric', month: 'long' })}
        </p>
      </div>
      <div className="w-full max-w-[520px]">
        <form
          className="relative"
          onSubmit={(event) => {
            event.preventDefault()
            const url = browserAddress(typed, search)
            if (!url) return
            onOpen(url)
            setTyped('')
          }}
        >
          <Search className="absolute left-4 top-1/2 -translate-y-1/2 text-app-text-muted" size={16} />
          <input
            className="h-11 w-full rounded-full border border-app-border-subtle bg-app-surface pl-11 pr-4 text-[var(--font-size-base)] text-app-text outline-none transition-colors duration-150 placeholder:text-app-text-muted focus:border-app-primary"
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
            placeholder={t('chat.panels.browserPanel.searchOrEnterASite')}
            aria-label={t('chat.panels.browserPanel.address')}
            spellCheck={false}
          />
        </form>
        <div className="mt-4 grid grid-cols-4 gap-2">
          {TILES.map((tile) => (
            <button
              key={tile.url}
              className="flex cursor-pointer flex-col items-center gap-1.5 rounded-xl border border-transparent bg-transparent p-2 transition-colors duration-150 hover:border-app-border-subtle hover:bg-[var(--surface-hover)]"
              type="button"
              onClick={() => onOpen(tile.url)}
              title={tile.url}
            >
              <span className="flex size-10 items-center justify-center rounded-full bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[15px] font-bold text-[var(--accent-text)]">
                {tile.name[0]}
              </span>
              <span className="max-w-full truncate text-[var(--font-size-2xs)] font-semibold text-app-text-secondary">{tile.name}</span>
            </button>
          ))}
        </div>
        <p className="m-0 mt-7 text-center text-[var(--font-size-2xs)] text-app-text-muted">{t('chat.panels.browserPanel.homeHint')}</p>
      </div>
    </div>
  )
}
