import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { ArrowRightUp, Close, Globe, Left, Minus, Plus, Refresh, Right, ShareOne } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'
import { fetchBrowserSettings } from '@renderer/components/config/browser/browserApi'
import type { BrowserPanelState } from '@renderer/native/types'
import { WindowMaximizeIcon } from '@renderer/components/ui/WindowControlIcon'
import { useCoveredByDialog } from './useCoveredByDialog'
import { BROWSER_ROOM } from './browserRoom'

const CONTROL_CSS =
  'flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-app-text-secondary transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text disabled:cursor-default disabled:opacity-35 disabled:hover:bg-transparent'

const EMPTY: BrowserPanelState = { activeTabId: null, tabs: [] }

/**
 * The browser of the conversation, drawn by Chromium inside the window (a native view of the shell, no pictures): tabs, an address bar,
 * and the page itself in the place of the empty area below. The agent's Playwright server drives the same tabs through the app's DevTools
 * port; the person watches, steps in, and plays a video in another tab meanwhile.
 */
export function EmbeddedBrowserPanel({
  url,
  contextId = 'chat',
  isMaximized = false,
  onClose,
  onToggleMaximize
}: {
  url?: string
  contextId?: string
  isMaximized?: boolean
  onClose?: () => void
  onToggleMaximize?: () => void
}) {
  const { t } = useTranslation('chat')
  const browser = native?.browser
  const area = useRef<HTMLDivElement>(null)
  const [state, setState] = useState<BrowserPanelState>(EMPTY)
  const [address, setAddress] = useState('')
  const [editing, setEditing] = useState(false)
  const covered = useCoveredByDialog(area)
  const active = state.tabs.find((tab) => tab.id === state.activeTabId) ?? null

  // The engine a lone word is looked up with is the person's choice in the settings: the shell is told, now and whenever the window
  // is looked at again (a choice made in the settings while this panel stayed open).
  useEffect(() => {
    if (!browser?.setSearch) return
    const tell = () => {
      void fetchBrowserSettings()
        .then((settings) => {
          const engine = settings.search_engines?.find((found) => found.id === settings.search)
          if (engine) void browser.setSearch?.(engine.url)
        })
        .catch(() => undefined)
    }
    tell()
    window.addEventListener('focus', tell)
    return () => window.removeEventListener('focus', tell)
  }, [browser])

  // The pages are given thin scrollbars in the app's own colours, whichever theme is on: the shell is told them, and again at each change.
  useEffect(() => {
    if (!browser?.setLook) return
    const tell = () => {
      const style = getComputedStyle(document.documentElement)
      const track = style.getPropertyValue('--surface-root').trim()
      const thumb = style.getPropertyValue('--border-strong').trim()
      if (track && thumb) void browser.setLook?.({ track, thumb })
    }
    tell()
    const observer = new MutationObserver(tell)
    observer.observe(document.documentElement, { attributes: true })
    observer.observe(document.body, { attributes: true })
    return () => observer.disconnect()
  }, [browser])

  const bounds = useCallback(() => {
    const rect = area.current?.getBoundingClientRect()
    return rect ? { x: rect.left, y: rect.top, width: rect.width, height: rect.height } : undefined
  }, [])

  // The view takes the place of the area: shown when the panel is, moved and sized with it, taken off when it goes (or a dialog is over it).
  useLayoutEffect(() => {
    if (!browser) return undefined
    let alive = true
    const place = () => {
      const rect = bounds()
      if (rect && alive) void browser.setBounds(contextId, rect).catch(() => undefined)
    }
    const observer = new ResizeObserver(place)
    if (area.current) observer.observe(area.current)
    window.addEventListener('resize', place)
    const unsubscribe = browser.onStateChange(contextId, (next) => alive && setState(next))
    void browser
      .show(contextId, bounds())
      .then((first) => {
        if (!alive) return
        setState(first)
        if (url && first.tabs.every((tab) => tab.url !== url)) void browser.navigate(contextId, url).catch(() => undefined)
      })
      .catch(() => undefined)
    return () => {
      alive = false
      observer.disconnect()
      window.removeEventListener('resize', place)
      unsubscribe()
      void browser.hide(contextId).catch(() => undefined)
    }
    // The panel is shown once per context; a link it was opened for is handled in that first show.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [browser, contextId])

  // The room the view takes at the right of the window is told to the page: what stands there by itself (a notice) moves
  // beside it instead of covering it.
  useEffect(() => {
    const element = area.current
    if (!element) return undefined
    const root = document.documentElement
    const tell = () => root.style.setProperty(BROWSER_ROOM, `${Math.max(0, window.innerWidth - element.getBoundingClientRect().left)}px`)
    const watcher = new ResizeObserver(tell)
    watcher.observe(element)
    window.addEventListener('resize', tell)
    tell()
    return () => {
      watcher.disconnect()
      window.removeEventListener('resize', tell)
      root.style.removeProperty(BROWSER_ROOM)
    }
  }, [browser])

  useEffect(() => {
    if (covered) void browser?.hide(contextId).catch(() => undefined)
    else void browser?.show(contextId, bounds()).catch(() => undefined)
  }, [covered, browser, contextId, bounds])

  useEffect(() => {
    if (!editing) setAddress(active?.url && active.url !== 'about:blank' ? active.url : '')
  }, [active?.url, editing])

  if (!browser) return null

  return (
    <div className="flex h-full min-h-0 flex-col bg-app-surface">
      <div className="flex shrink-0 items-center gap-1 overflow-x-auto border-b border-[var(--border-soft)] px-2 pt-1.5">
        {state.tabs.map((tab) => (
          <div
            key={tab.id}
            className={`group flex max-w-[180px] min-w-[96px] items-center gap-1.5 rounded-t-md px-2.5 py-1.5 text-[12px] ${tab.id === state.activeTabId ? 'bg-[var(--surface-panel)] text-app-text' : 'cursor-pointer text-app-text-muted hover:bg-[var(--surface-hover)]'}`}
            onClick={() => void browser.switchTab(contextId, tab.id)}
            role="tab"
            aria-selected={tab.id === state.activeTabId}
          >
            {tab.status === 'loading' ? (
              <span className="size-3 shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent" aria-hidden="true" />
            ) : (
              <Globe theme="outline" size={13} className="shrink-0" />
            )}
            <span className="min-w-0 flex-1 truncate">{tab.label}</span>
            <button
              type="button"
              aria-label={t('chat.panels.computerPanel.closeTab', { defaultValue: 'Close the tab' })}
              className="flex size-4 shrink-0 cursor-pointer items-center justify-center rounded border-0 bg-transparent text-app-text-muted opacity-0 hover:bg-[var(--surface-hover)] group-hover:opacity-100"
              onClick={(event) => {
                event.stopPropagation()
                void browser.closeTab(contextId, tab.id)
              }}
            >
              <Close theme="outline" size={11} />
            </button>
          </div>
        ))}
        <button type="button" className={CONTROL_CSS} aria-label={t('chat.panels.computerPanel.newTab', { defaultValue: 'New tab' })} onClick={() => void browser.newTab(contextId)}>
          <Plus theme="outline" size={14} />
        </button>
        <span className="ml-auto" />
        {onToggleMaximize && (
          <button
            type="button"
            className={CONTROL_CSS}
            aria-label={isMaximized ? t('chat.panels.browserPanel.restore') : t('chat.panels.browserPanel.maximize')}
            title={isMaximized ? t('chat.panels.browserPanel.restore') : t('chat.panels.browserPanel.maximize')}
            onClick={onToggleMaximize}
          >
            <WindowMaximizeIcon />
          </button>
        )}
        {onClose && (
          <button type="button" className={CONTROL_CSS} aria-label={t('chat.panels.computerPanel.close', { defaultValue: 'Close' })} onClick={onClose}>
            <Close theme="outline" size={14} />
          </button>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1 px-2 py-1.5">
        <button type="button" className={CONTROL_CSS} disabled={!active?.canGoBack} aria-label="Back" onClick={() => void browser.back(contextId)}>
          <Left theme="outline" size={15} />
        </button>
        <button type="button" className={CONTROL_CSS} disabled={!active?.canGoForward} aria-label="Forward" onClick={() => void browser.forward(contextId)}>
          <Right theme="outline" size={15} />
        </button>
        <button type="button" className={CONTROL_CSS} aria-label="Reload" onClick={() => void browser.reload(contextId)}>
          <Refresh theme="outline" size={14} />
        </button>
        <input
          value={address}
          onChange={(event) => setAddress(event.target.value)}
          onFocus={(event) => {
            setEditing(true)
            event.currentTarget.select()
          }}
          onBlur={() => setEditing(false)}
          onKeyDown={(event) => {
            if (event.key !== 'Enter') return
            setEditing(false)
            event.currentTarget.blur()
            void browser.navigate(contextId, address)
          }}
          spellCheck={false}
          placeholder={t('chat.panels.computerPanel.addressPlaceholder', { defaultValue: 'Search or type an address' })}
          aria-label="Address"
          className="h-7 min-w-0 flex-1 rounded-full border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[12.5px] text-app-text outline-none focus:border-[var(--accent-primary)]"
        />
        {browser.zoom && (
          <div className="flex shrink-0 items-center" role="group" aria-label={t('chat.panels.computerPanel.zoom', { defaultValue: 'Zoom' })}>
            <button type="button" className={CONTROL_CSS} aria-label={t('chat.panels.computerPanel.zoomOut', { defaultValue: 'Zoom out' })} onClick={() => void browser.zoom?.(contextId, 'out')}>
              <Minus theme="outline" size={13} />
            </button>
            <button
              type="button"
              className="h-7 min-w-[40px] shrink-0 cursor-pointer rounded-md border-0 bg-transparent px-1 text-[11.5px] tabular-nums text-app-text-secondary hover:bg-[var(--surface-hover)] hover:text-app-text"
              title={t('chat.panels.computerPanel.zoomReset', { defaultValue: 'Back to 100 %' })}
              onClick={() => void browser.zoom?.(contextId, 'reset')}
            >
              {Math.round((active?.zoom ?? 1) * 100)}%
            </button>
            <button type="button" className={CONTROL_CSS} aria-label={t('chat.panels.computerPanel.zoomIn', { defaultValue: 'Zoom in' })} onClick={() => void browser.zoom?.(contextId, 'in')}>
              <Plus theme="outline" size={13} />
            </button>
          </div>
        )}
        {browser.shareTab && active && !active.agent && (
          <button
            type="button"
            className={`${CONTROL_CSS} ${active.shared ? 'bg-[var(--accent-subtle)] text-[var(--accent-primary)]' : ''}`}
            aria-pressed={Boolean(active.shared)}
            aria-label={active.shared ? t('chat.panels.computerPanel.unshareTab', { defaultValue: 'Stop sharing this tab with the agent' }) : t('chat.panels.computerPanel.shareTab', { defaultValue: 'Share this tab with the agent' })}
            title={active.shared ? t('chat.panels.computerPanel.unshareTab', { defaultValue: 'Stop sharing this tab with the agent' }) : t('chat.panels.computerPanel.shareTab', { defaultValue: 'Share this tab with the agent' })}
            onClick={() => void browser.shareTab?.(contextId, active.id, !active.shared)}
          >
            <ShareOne theme="outline" size={14} />
          </button>
        )}
        <button type="button" className={CONTROL_CSS} disabled={!active?.url || active.url === 'about:blank'} aria-label="Open in your browser" onClick={() => active && void native?.openExternal(active.url)}>
          <ArrowRightUp theme="outline" size={14} />
        </button>
      </div>
      {/* The page is a native view drawn over this area: nothing is rendered here. */}
      <div ref={area} className="min-h-0 flex-1 bg-[var(--surface-root)]" />
    </div>
  )
}
