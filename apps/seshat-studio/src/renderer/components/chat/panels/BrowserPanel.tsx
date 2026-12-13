import { useEffect, useRef, useState } from 'react'
import { ArrowRightUp, Close, Globe, Left, Plus, Refresh, Right } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { WindowCloseIcon, WindowMaximizeIcon } from '@renderer/components/ui/WindowControlIcon'
import { native } from '@renderer/native'
import { DEFAULT_SEARCH, browserAddress } from '@renderer/lib/browserAddress'
import { fetchBrowserSettings } from '@renderer/components/config/browser/browserApi'
import { BrowserHome } from './BrowserHome'
import { NAMED_KEYS, useLiveBrowser } from './liveBrowser'
import { heldMask, hostButton, nextPress, safeCursor, type Press } from './pointer'

/** A notice in the middle of the page's place: no picture yet, or no conversation to show. */
const NOTICE_CSS =
  'flex h-full flex-col items-center justify-center gap-2 px-6 text-center text-[var(--font-size-sm)] text-app-text-muted'

const CONTROL_CSS =
  'flex shrink-0 cursor-pointer items-center justify-center border-0 bg-transparent text-app-text-secondary transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text disabled:cursor-default disabled:opacity-35 disabled:hover:bg-transparent disabled:hover:text-app-text-secondary'

/** How often the turns of the wheel are sent, gathered. */
const WHEEL_MS = 60
/** The widths a page may take, in CSS pixels: a desktop layout at least, and the width pages open at at most. */
const PAGE_WIDTH = { min: 800, max: 1280 }
/** How many page pixels a pixel of the panel shows: a page drawn at about two thirds of its size stays readable. */
const PAGE_SCALE = 1.5
/** How long the panel's size must hold before the page takes it. */
const RESIZE_MS = 250
/** How often the pointer's place is told to the page while nothing is pressed, and while a drag selects. */
const HOVER_MS = 60
const DRAG_MS = 30

type FrameControls = { isMaximized?: boolean; onClose?: () => void; onToggleMaximize?: () => void }

/** A page with no address of its own, a new tab: the panel shows its home for it, not an empty sheet. */
const blankUrl = (url: string) => /^(about:(blank|newtab)|chrome:\/\/newtab)/i.test(url)

/** The session a panel context names (`session:<id>`); the shared chat panel has none. */
function sessionOf(contextId: string): string | null {
  return contextId.startsWith('session:') ? contextId.slice('session:'.length) || null : null
}

/** A page fetching its document: a turning ring, the panel's sign that something is on its way. */
function Spinner({ size }: { size: number }) {
  return (
    <span
      className="shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent"
      style={{ width: size, height: size }}
      aria-hidden="true"
    />
  )
}

/**
 * The agent's browser, live from the host (14.10b3): the conversation's active page as the host streams it, its pages
 * and address. The person can take over: a click, the wheel, keys and text go to the page as real input, and the agent
 * takes a new snapshot before it acts on a page the person touched.
 */
export function BrowserPanel({ url, contextId = 'chat', isMaximized = false, onClose, onToggleMaximize }: { url?: string; contextId?: string } & FrameControls) {
  const { t } = useTranslation('chat')
  const sessionId = sessionOf(contextId)
  const { view, frame, error, send } = useLiveBrowser(sessionId)
  const active = view.pages.find((page) => page.id === view.active) ?? null
  // Who is using the pages: the host says the person is, once they have acted on one, until the agent looks at it again.
  // Their browser then shows their controls, at their size, and the note about taking over goes (14.9d4j).
  const person = view.person && active !== null
  // The size given back to the agent is the host's (14.9d4l), at the look it takes the page again: this panel must not
  // resize the page under the snapshot the agent's next action rests on.
  const takenOver = useRef(false)
  const [address, setAddress] = useState('')
  const [editing, setEditing] = useState(false)
  // An address sent before the host had a page to show (the browser may still be starting): the panel keeps it in
  // sight with a spinner instead of falling back to its home, where nothing seemed to happen for seconds.
  const [pending, setPending] = useState<string | null>(url ?? null)
  // Where a lone word is looked up, as the browser settings name it; the host's default when they cannot be read.
  const [search, setSearch] = useState(DEFAULT_SEARCH)
  useEffect(() => {
    let current = true
    void fetchBrowserSettings()
      .then((settings) => {
        const engine = settings.search_engines?.find((found) => found.id === settings.search)
        if (current && engine) setSearch(engine.url)
      })
      .catch(() => undefined)
    return () => {
      current = false
    }
  }, [])
  const imageRef = useRef<HTMLImageElement>(null)
  // The keyboard goes to a hidden field over the page: what is typed there (accents through dead keys and input methods
  // included) is sent as text, the named keys as keys.
  const keysRef = useRef<HTMLTextAreaElement>(null)
  const wheel = useRef<{ x: number; y: number; dx: number; dy: number; timer?: number }>({ x: 0, y: 0, dx: 0, dy: 0 })
  // The pointer over the page: what is under it (the cursor the page asks for, the link), told by the host as it moves.
  const [hover, setHover] = useState<{ cursor: string; link: string | null }>({ cursor: 'default', link: null })
  const hoverState = useRef({ busy: false, at: 0 })
  // A press that has not come up yet (a click, or a drag that selects), the last press for double clicks, and the
  // presses and moves sent in the order they were made.
  const dragging = useRef<{ button: number; count: number; moved: number } | null>(null)
  const lastPress = useRef<Press | null>(null)
  const ordered = useRef<Promise<unknown>>(Promise.resolve())

  // The tab the host keeps for a new page stays there -- the agent has it, its snapshots answer -- but the panel draws its
  // home for it instead of the blank sheet, so a search here navigates that page (14.9d4q, 14.9d4r). A page that is
  // fetching its document is drawn as a loading page even while its address is still `about:blank`.
  const shown = active && (active.loading || !blankUrl(active.url)) ? active : null
  // It is fetching a document (a link was clicked, the bar went somewhere, the page reloads): its tab and the panel say
  // so until the first picture of the new one comes (14.9d4s).
  const loading = shown?.loading === true
  // The address bar follows the page the panel draws, except while the person types in it. No page (closed, or never
  // opened) means no address: it used to keep the closed page's one above the home. A page Chromium shows when a
  // navigation fails (`chrome-error://chromewebdata/`) is not an address of this browser: the bar keeps what was typed.
  const pageUrl = shown && !/^chrome(-error)?:/i.test(shown.url) ? shown.url : null
  useEffect(() => {
    if (editing) return
    if (!active) {
      setAddress('')
      return
    }
    if (pageUrl) {
      setAddress(pageUrl)
      return
    }
    // A tab with no address of its own keeps the address just sent, else its bar is empty; a page that failed keeps
    // what was typed (the `chrome-error` address is not one the bar should show).
    if (blankUrl(active.url)) setAddress(pending ?? '')
  }, [active, pageUrl, editing, pending])

  // The pending address is over once a page is there to show, or when the host refused it.
  const pendingUrl = pending && !shown ? pending : null
  // The address waits for the page to commit its own: a blank `about:blank` while a navigation starts is not one.
  useEffect(() => {
    if (pending && shown && !blankUrl(shown.url)) setPending(null)
  }, [shown, pending])
  // A link the panel was opened for: its address is shown from the first frame, before the host has a tab.
  useEffect(() => {
    if (url) setPending(url)
  }, [url])
  useEffect(() => {
    if (error) setPending(null)
  }, [error])
  useEffect(() => {
    if (!pending) return
    const timer = window.setTimeout(() => setPending(null), 20_000)
    return () => window.clearTimeout(timer)
  }, [pending])

  useEffect(() => () => window.clearTimeout(wheel.current.timer), [])

  // The page takes the panel's shape, so it fills the panel: a width from the panel's (a desktop layout at least), and
  // the height that keeps the panel's proportions; again when another page becomes the active one (pages open at
  // 1280 x 800). Once the person has taken the panel over, the page takes the panel's own size instead, so it lays
  // itself out for a browser of that width and its text is at its real size (14.9d4j).
  const viewportRef = useRef<HTMLDivElement>(null)
  const activeId = view.active
  useEffect(() => {
    if (person) takenOver.current = true
    const element = viewportRef.current
    if (!element || !activeId) return
    let timer: number | undefined
    let sent = ''
    const fit = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(() => {
        // The agent has the page again, at its own size, which this panel leaves alone.
        if (!person && takenOver.current) return
        const { width, height } = element.getBoundingClientRect()
        if (width < 50 || height < 50) return
        const pageWidth = person
          ? Math.round(width)
          : Math.min(PAGE_WIDTH.max, Math.max(PAGE_WIDTH.min, Math.round(width * PAGE_SCALE)))
        const pageHeight = person ? Math.round(height) : Math.round((pageWidth * height) / width)
        const key = `${activeId}:${pageWidth}x${pageHeight}`
        if (key === sent) return
        sent = key
        void send({ type: 'viewport', width: pageWidth, height: pageHeight })
      }, RESIZE_MS)
    }
    const observer = new ResizeObserver(fit)
    observer.observe(element)
    fit()
    return () => {
      observer.disconnect()
      window.clearTimeout(timer)
    }
  }, [activeId, send, person])

  const externalUrl = shown && /^https?:\/\//i.test(shown.url) ? shown.url : null

  /** A place on the picture as a place on the page, in its CSS pixels. */
  function pagePoint(event: { clientX: number; clientY: number }) {
    const image = imageRef.current
    if (!image || !frame) return null
    const rect = image.getBoundingClientRect()
    if (rect.width < 1 || rect.height < 1) return null
    return {
      x: Math.round(((event.clientX - rect.left) * frame.width) / rect.width),
      y: Math.round(((event.clientY - rect.top) * frame.height) / rect.height)
    }
  }

  function onWheel(event: React.WheelEvent) {
    const point = pagePoint(event)
    if (!point) return
    const gathered = wheel.current
    gathered.x = point.x
    gathered.y = point.y
    gathered.dx += event.deltaX
    gathered.dy += event.deltaY
    if (gathered.timer !== undefined) return
    gathered.timer = window.setTimeout(() => {
      const { x, y, dx, dy } = wheel.current
      wheel.current = { x, y, dx: 0, dy: 0 }
      void send({ type: 'wheel', x, y, dx, dy })
    }, WHEEL_MS)
  }

  /** Sends a step of the pointer after the ones before it, so a press, the drag and the release reach the page in order. */
  function inOrder(input: Parameters<typeof send>[0]) {
    ordered.current = ordered.current.then(() => send(input))
  }

  function onPointerDown(event: React.PointerEvent<HTMLImageElement>) {
    const point = pagePoint(event)
    if (!point) return
    event.preventDefault()
    keysRef.current?.focus({ preventScroll: true })
    event.currentTarget.setPointerCapture(event.pointerId)
    const press = nextPress(lastPress.current, event.timeStamp, point.x, point.y)
    lastPress.current = press
    const button = hostButton(event.button)
    dragging.current = { button, count: press.count, moved: 0 }
    inOrder({ type: 'pointer', phase: 'down', x: point.x, y: point.y, button, count: press.count })
  }

  function onPointerMove(event: React.PointerEvent<HTMLImageElement>) {
    const point = pagePoint(event)
    if (!point) return
    const state = hoverState.current
    const now = event.timeStamp
    if (dragging.current) {
      if (now - dragging.current.moved < DRAG_MS) return
      dragging.current.moved = now
      inOrder({ type: 'pointer', phase: 'move', x: point.x, y: point.y, held: heldMask(dragging.current.button) })
      return
    }
    // One question at a time, and not too often: the pointer is only asked about when the last answer is in.
    if (state.busy || now - state.at < HOVER_MS) return
    state.busy = true
    state.at = now
    void send({ type: 'pointer', phase: 'move', x: point.x, y: point.y, held: 0 }, { quiet: true })
      .then((reply) => {
        if (reply) setHover({ cursor: safeCursor(reply.cursor), link: reply.link ?? null })
      })
      .finally(() => {
        state.busy = false
      })
  }

  function onPointerUp(event: React.PointerEvent<HTMLImageElement>) {
    const held = dragging.current
    if (!held) return
    dragging.current = null
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId)
    const point = pagePoint(event)
    if (point) inOrder({ type: 'pointer', phase: 'up', x: point.x, y: point.y, button: held.button, count: held.count })
  }

  function onKeyDown(event: React.KeyboardEvent<HTMLTextAreaElement>) {
    // Copy takes what is selected in the page, which the page's own picture cannot give.
    if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === 'c') {
      event.preventDefault()
      void send({ type: 'copy' }, { quiet: true }).then((reply) => {
        if (reply?.selection) void navigator.clipboard?.writeText(reply.selection).catch(() => undefined)
      })
      return
    }
    if (event.nativeEvent.isComposing || event.ctrlKey || event.metaKey || event.altKey) return
    if (NAMED_KEYS.has(event.key)) {
      event.preventDefault()
      void send({ type: 'key', key: event.key })
    }
  }

  /** Sends an address: the conversation's active page navigates when it has one, a blank tab included; else one opens. */
  function go(url: string) {
    if (!shown) setPending(url)
    // The conversation's blank page takes the address itself, when it has one; no page at all means a new one.
    void send(active ? { type: 'navigate', url } : { type: 'open', url })
  }

  /** Sends what reached the hidden field (typed, composed or pasted) and empties it. */
  function sendTyped(field: HTMLTextAreaElement) {
    const text = field.value
    field.value = ''
    if (text) void send({ type: 'text', text })
  }

  // The person's own browser is drawn at their size: their controls, their icons, their address bar.
  const control = `${CONTROL_CSS} ${person ? 'size-9 rounded-[8px]' : 'size-7 rounded-[7px]'}`
  const icon = person ? 16 : 12

  return (
    <div className="flex h-full min-h-[420px] flex-col overflow-hidden bg-app-bg">
      <div className="flex shrink-0 items-center gap-1 border-b border-app-border-subtle bg-app-surface px-2 pb-1.5 pt-2">
        <div className="flex min-w-0 flex-1 gap-1 overflow-x-auto">
          {view.pages.map((page) => (
            <div
              key={page.id}
              className={[
                'flex shrink-0 items-center rounded-[7px] border transition-colors duration-150',
                person ? 'max-w-[240px] pr-1' : 'max-w-[180px] pr-0.5',
                page.id === view.active
                  ? 'border-app-border-subtle bg-app-bg'
                  : 'border-transparent hover:bg-[var(--surface-hover)]'
              ].join(' ')}
            >
              <button
                type="button"
                className={[
                  'flex min-w-0 cursor-pointer items-center border-0 bg-transparent text-left font-semibold transition-colors duration-150',
                  person ? 'gap-2 py-2 pl-2.5 pr-1.5 text-[var(--font-size-sm)]' : 'gap-1.5 py-1.5 pl-2 pr-1 text-[var(--font-size-2xs)]',
                  page.id === view.active ? 'text-app-text' : 'text-app-text-muted hover:text-app-text'
                ].join(' ')}
                onClick={() => void send({ type: 'select', page_id: page.id })}
                title={page.url}
              >
                {page.loading ? <Spinner size={person ? 14 : 11} /> : <Globe size={person ? 14 : 11} />}
                <span className="min-w-0 overflow-hidden text-ellipsis whitespace-nowrap">
                  {page.title || (blankUrl(page.url) ? t('chat.panels.browserPanel.newTab') : page.url)}
                </span>
              </button>
              <button
                type="button"
                className={[
                  'flex shrink-0 cursor-pointer items-center justify-center rounded-[4px] border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text',
                  person ? 'size-5' : 'size-4'
                ].join(' ')}
                onClick={() => void send({ type: 'close', page_id: page.id })}
                aria-label={t('chat.panels.browserPanel.closeTab')}
                title={t('chat.panels.browserPanel.closeTab')}
              >
                <Close size={person ? 11 : 9} />
              </button>
            </div>
          ))}
        </div>
        <button
          className={control}
          type="button"
          onClick={() => void send({ type: 'new_page' })}
          aria-label={t('chat.panels.browserPanel.newTab')}
          title={t('chat.panels.browserPanel.newTab')}
        >
          <Plus size={icon} />
        </button>
        {onToggleMaximize && (
          <button className={control} type="button" onClick={onToggleMaximize} aria-label={isMaximized ? t('chat.panels.browserPanel.restore') : t('chat.panels.browserPanel.maximize')} title={isMaximized ? t('chat.panels.browserPanel.restore') : t('chat.panels.browserPanel.maximize')}>
            <WindowMaximizeIcon />
          </button>
        )}
        {onClose && (
          <button className={control} type="button" onClick={onClose} aria-label={t('chat.panels.browserPanel.close')} title={t('chat.panels.browserPanel.close')}>
            <WindowCloseIcon />
          </button>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1 border-b border-app-border-subtle bg-app-surface px-2 py-1.5">
        <button className={control} type="button" disabled={!active} onClick={() => void send({ type: 'back' })} aria-label={t('chat.panels.browserPanel.back')}>
          <Left size={icon} />
        </button>
        <button className={control} type="button" disabled={!active} onClick={() => void send({ type: 'forward' })} aria-label={t('chat.panels.browserPanel.forward')}>
          <Right size={icon} />
        </button>
        <button className={control} type="button" disabled={!active} onClick={() => void send({ type: 'reload' })} aria-label={t('chat.panels.browserPanel.reload')}>
          <Refresh size={icon} />
        </button>
        <form
          className="min-w-0 flex-1"
          onSubmit={(event) => {
            event.preventDefault()
            const url = browserAddress(address, search)
            if (!url) return
            // With no page open the host starts its browser for the address (the other inputs need a page, and the host
            // refuses them while the agent is the one using it).
            go(url)
            setEditing(false)
          }}
        >
          <input
            className={[
              'w-full border border-app-border-subtle bg-app-bg text-app-text outline-none transition-colors duration-150 placeholder:text-app-text-muted focus:border-app-primary disabled:opacity-60',
              person ? 'h-9 rounded-[9px] px-3 text-[var(--font-size-base)]' : 'h-7 rounded-[8px] px-2.5 text-[var(--font-size-sm)]'
            ].join(' ')}
            value={address}
            disabled={!sessionId}
            onFocus={() => setEditing(true)}
            onBlur={() => setEditing(false)}
            onChange={(event) => setAddress(event.target.value)}
            placeholder={t('chat.panels.browserPanel.searchOrEnterASite')}
            aria-label={t('chat.panels.browserPanel.address')}
            spellCheck={false}
          />
        </form>
        <button
          className={control}
          type="button"
          onClick={() => {
            if (externalUrl) void native?.openExternal?.(externalUrl).catch(() => undefined)
          }}
          disabled={!externalUrl}
          aria-label={t('chat.panels.browserPanel.openInSystemBrowser')}
          title={t('chat.panels.browserPanel.openInSystemBrowser')}
        >
          <ArrowRightUp size={icon} />
        </button>
      </div>
      {error && <div className="shrink-0 border-b border-app-border-subtle bg-app-surface px-3 py-1.5 text-[var(--font-size-2xs)] text-[var(--accent-danger)]">{error}</div>}
      <div ref={viewportRef} className="relative min-h-[260px] flex-1 overflow-auto bg-app-bg">
        {frame && shown ? (
          <div className="flex justify-center" onWheel={onWheel}>
            <textarea
              ref={keysRef}
              aria-label={t('chat.panels.browserPanel.livePage')}
              className="absolute left-0 top-0 size-px resize-none overflow-hidden border-0 p-0 opacity-0"
              autoComplete="off"
              autoCorrect="off"
              spellCheck={false}
              onKeyDown={onKeyDown}
              onInput={(event) => {
                if (!(event.nativeEvent as InputEvent).isComposing) sendTyped(event.currentTarget)
              }}
              onCompositionEnd={(event) => sendTyped(event.currentTarget)}
            />
            {/* Never drawn larger than the page itself: a page at the person's size (their own browser) stays sharp
                instead of being stretched to a wider panel. */}
            <div className="relative">
              <img
                ref={imageRef}
                src={`data:image/jpeg;base64,${frame.data}`}
                alt={shown.title || shown.url}
                draggable={false}
                className="block h-auto max-w-full touch-none select-none bg-white"
                style={{ cursor: hover.cursor }}
                onPointerDown={onPointerDown}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onPointerCancel={onPointerUp}
                onPointerLeave={() => setHover({ cursor: 'default', link: null })}
                onContextMenu={(event) => event.preventDefault()}
              />
              {hover.link && (
                // Where a link goes, as a browser shows it, so a picture is told from a page that can be clicked.
                <div className="pointer-events-none absolute bottom-1 left-1 z-10 max-w-[85%] truncate rounded-[6px] border border-app-border-subtle bg-app-surface px-2 py-0.5 text-[var(--font-size-2xs)] text-app-text-secondary shadow-sm">
                  {hover.link}
                </div>
              )}
            </div>
          </div>
        ) : shown ? (
          // A page with no picture yet: its address and a spinner, so a slow page never looks like a still one.
          <div className={NOTICE_CSS}>
            <Spinner size={18} />
            <span className="max-w-full truncate">{pending && blankUrl(shown.url) ? pending : shown.url}</span>
          </div>
        ) : pendingUrl ? (
          // The address was sent and the host has no page for it yet: the panel waits here rather than going home.
          <div className={NOTICE_CSS}>
            <Spinner size={18} />
            <span className="max-w-full truncate">{pendingUrl}</span>
          </div>
        ) : sessionId ? (
          // No page yet, or a blank one: a browser's home, not an empty pane (14.9d4p, 14.9d4q).
          <BrowserHome search={search} onOpen={go} />
        ) : (
          <div className={NOTICE_CSS}>
            <Globe size={18} />
            <span>{t('chat.panels.browserPanel.noConversation')}</span>
          </div>
        )}
        {frame && loading && (
          // The last picture stays under a spinner: a page being fetched from here used to look idle for seconds.
          <div className="absolute inset-0 flex cursor-wait items-center justify-center bg-app-bg/50">
            <Spinner size={22} />
          </div>
        )}
      </div>
      {/* The note is for the agent's view; it has no place in the person's own browser. */}
      {frame && shown && !person && <div className="shrink-0 border-t border-app-border-subtle bg-app-surface px-3 py-1 text-[var(--font-size-2xs)] text-app-text-muted">{t('chat.panels.browserPanel.takeOverHint')}</div>}
    </div>
  )
}
