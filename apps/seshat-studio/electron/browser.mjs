// The browser inside the window: one `WebContentsView` per tab, drawn by Chromium itself over the panel's place (no pictures), in the
// app's default session, which lasts (a sign-in stays). The agent's Playwright server drives the same tabs the person sees, through
// the relay (`cdp-relay.mjs`, which knows these tabs and nothing else of the app): the person watches, steps in, plays a video in
// another tab. Every tab stays on the window, shown or not, so that it goes on drawing for the agent.
import { randomBytes, randomUUID } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

// A new tab opens on a small page of its own, not on `about:blank`, so that it has an address the agent's Playwright server can show.
// It is the person's home too: a clock, a search box and a few shortcuts (new-tab.html), titled `New tab` as before.
const NEW_TAB = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'new-tab.html'), 'utf8')
const BLANK_PREFIX = 'data:text/html;charset=utf-8,' + encodeURIComponent('<!doctype html>')
/** The engine a lone word is looked up with until the app says which the person chose: the host's own first one. */
export const DEFAULT_SEARCH = 'https://www.bing.com/search?q='
/** The new tab's page, its search box going to `search`. */
const blankPage = (search) => 'data:text/html;charset=utf-8,' + encodeURIComponent(NEW_TAB.replace('__SEARCH__', () => search.replace(/\\/g, '\\\\').replace(/'/g, "\\'")))
const isBlank = (url) => !url || url === 'about:blank' || url.startsWith(BLANK_PREFIX)

/**
 * What every page of the browser view is given over its own: thin scrollbars in the app's own colours, instead of the white
 * ones a page draws on a dark window. `look` is `{ track, thumb }`, the colours of the app's theme as the page of the app says them.
 */
export function scrollbarCss({ track, thumb }) {
  const safe = (value) => String(value).replace(/[^#0-9a-zA-Z(),.%\s-]/g, '')
  return `html::-webkit-scrollbar, body::-webkit-scrollbar, *::-webkit-scrollbar { width: 7px !important; height: 7px !important; background: ${safe(track)} !important; }
*::-webkit-scrollbar-track { background: ${safe(track)} !important; }
*::-webkit-scrollbar-thumb { background: ${safe(thumb)} !important; border-radius: 4px !important; }
*::-webkit-scrollbar-thumb:hover { background: ${safe(thumb)} !important; filter: brightness(1.25); }
*::-webkit-scrollbar-corner { background: ${safe(track)} !important; }`
}

/**
 * Shuts an agent context's session (14.10d3): what the engine does not answer itself cannot leave. Every address goes to a
 * proxy that is not there, loopback included (the same as the flags of the browser the engine starts), so a request the engine
 * does not pause and answer through its egress client fails: a WebSocket, a prefetch, a connection a page opens by itself. What
 * a person's tab does is not touched: this is for the sessions the agent alone drives. The page may also ask for nothing of the
 * machine (camera, location, notifications, clipboard...).
 */
export async function shut(ses) {
  await ses.setProxy({ mode: 'fixed_servers', proxyRules: 'http://127.0.0.1:9', proxyBypassRules: '<-loopback>' })
  ses.setPermissionRequestHandler((_web, _permission, done) => done(false))
  ses.setPermissionCheckHandler(() => false)
  // Nothing but the web's request and answer: no socket, no file transfer.
  ses.webRequest.onBeforeRequest({ urls: ['ws://*/*', 'wss://*/*', 'ftp://*/*', 'file://*/*'] }, (_details, done) => done({ cancel: true }))
}

/** The state the page shows of a context's tabs. */
function stateOf(context) {
  return {
    activeTabId: context.active,
    tabs: context.tabs.map((tab) => {
      const web = tab.view.webContents
      return {
        id: tab.id,
        label: isBlank(web.getURL()) ? 'New tab' : web.getTitle() || tab.url || 'New tab',
        url: isBlank(web.getURL()) ? '' : web.getURL() || tab.url || '',
        status: web.isLoading() ? 'loading' : 'ready',
        canGoBack: web.navigationHistory.canGoBack(),
        canGoForward: web.navigationHistory.canGoForward(),
        zoom: Math.round(web.getZoomFactor() * 100) / 100,
        // Whose it is, for the panel to say: the agent's own session, or the person's signed-in one that they lent it (14.10d4b).
        ...(tab.agent ? { agent: tab.agent } : {}),
        // Shared with the agent by the person (14.10d4c).
        ...(tab.shared ? { shared: true } : {})
      }
    })
  }
}

/** The steps of the page zoom, from half size to double. */
const ZOOM_STEPS = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2]
const nextZoom = (current, direction) => {
  if (direction === 'in') return ZOOM_STEPS.find((step) => step > current + 0.001) ?? ZOOM_STEPS.at(-1)
  return [...ZOOM_STEPS].reverse().find((step) => step < current - 0.001) ?? ZOOM_STEPS[0]
}

/**
 * The bounds in the window's own units. The page measures its panel in CSS pixels, which the window's zoom stretches; a view is placed in
 * device-independent pixels, which it does not: without the factor, a window zoomed from 100 % has its browser too big or too small for
 * the place it should fill.
 */
const rounded = (bounds, factor = 1) => ({
  x: Math.round(bounds.x * factor),
  y: Math.round(bounds.y * factor),
  width: Math.max(1, Math.round(bounds.width * factor)),
  height: Math.max(1, Math.round(bounds.height * factor))
})

/** Turns what the person typed or a link gave into an address Chromium can load; a lone word goes to `search`. */
function addressOf(text, search = DEFAULT_SEARCH) {
  const value = String(text ?? '').trim()
  if (!value) return 'about:blank'
  if (/^[a-z][a-z0-9+.-]*:/i.test(value)) return value
  if (/^[^\s]+\.[^\s]{2,}(\/.*)?$/.test(value) && !value.includes(' ')) return `https://${value}`
  return `${search}${encodeURIComponent(value)}`
}

/** The window, and the browser's views on it: `View` is Electron's `WebContentsView`. */
export function createBrowser({ window: getWindow, send, View, session: electronSession }) {
  const contexts = new Map()
  let counter = 0
  // The conversation on screen, or whose browser the person saw last: where a tab the agent asks for goes.
  let followed = null
  // Whether a dialog of the page is over where the views are drawn.
  let covered = false
  // The tab the agent acted on last, and the conversation on screen that is browsing, which that tab follows.
  let agentTab = null
  let claimed = null
  // Who is told of a tab that can be driven.
  const listeners = new Set()
  // The engine's contexts (14.10d): each an in-memory session of its own, so that what the agent signs in to is not the person's
  // and one conversation's cookies are not another's. Its tabs sit in the panel of the conversation on screen, as any tab does.
  const agentContexts = new Map()
  let contextCounter = 0
  // Where a lone word is looked up, and how the pages' scrollbars look: both the person's, told by the page of the app.
  let search = DEFAULT_SEARCH
  let look = null
  const blank = () => blankPage(search)
  // The tabs of the agent that are in the person's own session (lent by their say, 14.10d4b), by web contents id.
  const lentTabs = new Set()
  let lentGuarded = false
  // Who is told that the person took a shared tab back.
  const unsharedListeners = new Set()
  /** What the agent's tabs in the person's session may not do on their own: the sockets and files `shut` refuses to the others. */
  function guardLent() {
    if (lentGuarded || !electronSession?.defaultSession) return
    lentGuarded = true
    electronSession.defaultSession.webRequest.onBeforeRequest(
      { urls: ['ws://*/*', 'wss://*/*', 'ftp://*/*', 'file://*/*'] },
      (details, done) => done({ cancel: lentTabs.has(details.webContentsId) })
    )
  }

  const contextFor = (id) => {
    let context = contexts.get(id)
    if (!context) {
      // No bounds until a panel has measured its place.
      context = { id, tabs: [], active: null, bounds: null, shown: false }
      contexts.set(id, context)
    }
    return context
  }

  function emit(context) {
    send('browser-state', { contextId: context.id, state: stateOf(context) })
  }

  function makeTab(context, url, partition) {
    const view = new View({
      // No throttling when the window is covered or hidden: the agent keeps browsing, and a page that draws no frame fires no scroll event.
      webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, backgroundThrottling: false, ...(partition ? { partition } : {}) }
    })
    counter += 1
    // A tab may move to another conversation: what it reports goes to the one it is in.
    const tab = { id: `t${counter}`, view, url: url ?? '', context, partition }
    const web = view.webContents
    // Zoom of the page by the keys and the wheel, as a browser does: Ctrl and + - 0, Ctrl and the wheel.
    web.on('before-input-event', (event, input) => {
      if (input.type !== 'keyDown' || !(input.control || input.meta)) return
      const direction = input.key === '+' || input.key === '=' ? 'in' : input.key === '-' ? 'out' : input.key === '0' ? 'reset' : null
      if (!direction) return
      event.preventDefault()
      zoomTab(tab.context, tab, direction)
    })
    web.on('zoom-changed', (_event, direction) => zoomTab(tab.context, tab, direction))
    for (const event of ['did-start-loading', 'did-stop-loading', 'page-title-updated', 'did-navigate', 'did-navigate-in-page']) web.on(event, () => emit(tab.context))
    // A link that wants a window opens a tab of this browser, never a window of the app. It shows only where its opener does.
    web.setWindowOpenHandler(({ url: target }) => {
      // A window a page asks for stays in its own session.
      queueMicrotask(() => addTab(tab.context, target, tab.partition))
      return { action: 'deny' }
    })
    // Driven once it has a page: its debugger answers from then.
    // The scrollbars of each page it loads, in the app's colours.
    web.on('dom-ready', () => void styleTab(tab))
    const driven = () => {
      if (tab.driven || web.isDestroyed()) return
      tab.driven = true
      for (const listener of listeners) listener(web)
    }
    web.once('dom-ready', driven)
    web.once('did-stop-loading', driven)
    // A page that closes itself takes its tab with it.
    web.once('destroyed', () => {
      const { context: held } = tab
      const index = held.tabs.indexOf(tab)
      if (index < 0 || contexts.get(held.id) !== held) return
      leave(held, index)
      takeOff(tab)
      attach(held)
      emit(held)
    })
    context.tabs.push(tab)
    void web.loadURL(isBlank(url) ? blank() : addressOf(url, search)).catch(() => undefined)
    return tab
  }

  /** Gives the tab's page the scrollbars of the app's look; what a former look left is taken away first. */
  async function styleTab(tab) {
    const web = tab.view.webContents
    if (!look || web.isDestroyed()) return
    try {
      if (tab.cssKey) await web.removeInsertedCSS(tab.cssKey).catch(() => undefined)
      tab.cssKey = await web.insertCSS(scrollbarCss(look))
    } catch {
      // A page that is going: nothing to dress.
    }
  }

  function zoomTab(context, tab, direction) {
    const web = tab.view.webContents
    web.setZoomFactor(direction === 'reset' ? 1 : nextZoom(web.getZoomFactor(), direction))
    emit(context)
  }

  const windowFactor = () => getWindow()?.webContents.getZoomFactor() ?? 1

  const activeTab = (context) => context.tabs.find((tab) => tab.id === context.active) ?? null

  /**
   * Where a tab the panel does not show is: on the window, all of it but one pixel past the top left corner. Off the window
   * it would draw nothing, and the agent's clicks and pictures wait for a frame. It keeps the panel's size, or takes the
   * window's while its conversation has had no panel.
   */
  function tucked(window, context) {
    const { width, height } = context.bounds ? rounded(context.bounds, windowFactor()) : window.getContentBounds()
    return { x: 1 - width, y: 1 - height, width, height }
  }

  /** Puts every tab of the context on the window: the active one in the panel's place when the panel shows it, the others out of sight. */
  function attach(context) {
    const window = getWindow()
    if (!window || window.isDestroyed()) return
    const front = context.shown && context.bounds && !covered ? activeTab(context) : null
    for (const tab of context.tabs) {
      if (tab.view.webContents.isDestroyed()) continue
      if (!window.contentView.children.includes(tab.view)) window.contentView.addChildView(tab.view)
      tab.view.setBounds(tab === front ? rounded(context.bounds, windowFactor()) : tucked(window, context))
    }
  }

  /** Takes the view of a tab that goes off the window. */
  function takeOff(tab) {
    const window = getWindow()
    if (!window || window.isDestroyed()) return
    if (window.contentView.children.includes(tab.view)) window.contentView.removeChildView(tab.view)
  }

  /** Takes the tab at `index` out of its conversation; its neighbour becomes the active one if it was. */
  function leave(context, index) {
    const [tab] = context.tabs.splice(index, 1)
    if (context.active === tab.id) context.active = context.tabs[Math.max(0, index - 1)]?.id ?? null
    return tab
  }

  /** Brings the agent's tab to the conversation that browses, and makes it the one shown there. */
  function bring() {
    // A tab closed since, or whose conversation is gone, is held nowhere: nothing of it comes.
    if (!claimed || !everyTab().some(({ tab }) => tab === agentTab)) return
    const from = agentTab.context
    const to = contextFor(claimed)
    if (from === to && to.active === agentTab.id) return
    if (from !== to) {
      leave(from, from.tabs.indexOf(agentTab))
      to.tabs.push(agentTab)
      agentTab.context = to
      attach(from)
      emit(from)
    }
    to.active = agentTab.id
    attach(to)
    emit(to)
  }

  /** A new tab of the context, made its active one; it is in the panel's place only if the context is shown, else out of sight. */
  function addTab(context, url, partition) {
    const tab = makeTab(context, url, partition)
    context.active = tab.id
    attach(context)
    emit(context)
    return tab
  }

  function open(contextId, { url, bounds } = {}) {
    const context = contextFor(contextId)
    if (bounds) context.bounds = bounds
    const tab = makeTab(context, url)
    context.active = tab.id
    context.shown = true
    followed = contextId
    attach(context)
    emit(context)
    return context
  }

  const api = {
    show(contextId, bounds) {
      const context = contextFor(contextId)
      if (bounds) context.bounds = bounds
      if (context.tabs.length === 0) {
        const tab = makeTab(context, '')
        context.active = tab.id
      }
      context.shown = true
      followed = contextId
      attach(context)
      emit(context)
      return stateOf(context)
    },
    /** The conversation on screen, its panel open or not: a tab the agent opens goes to it. */
    follow(contextId) {
      followed = contextId
    },
    /** The conversation on screen that is browsing, whose the agent's tab becomes; `null` when none is. */
    claim(contextId) {
      claimed = contextId ?? null
      bring()
    },
    hide(contextId) {
      const context = contextFor(contextId)
      context.shown = false
      attach(context)
      return stateOf(context)
    },
    setBounds(contextId, bounds) {
      const context = contextFor(contextId)
      context.bounds = bounds
      attach(context)
      return stateOf(context)
    },
    navigate(contextId, url) {
      const context = contextFor(contextId)
      const tab = activeTab(context) ?? makeTab(context, '')
      context.active = tab.id
      void tab.view.webContents.loadURL(addressOf(url, search)).catch(() => undefined)
      attach(context)
      return stateOf(context)
    },
    back(contextId) {
      const context = contextFor(contextId)
      activeTab(context)?.view.webContents.navigationHistory.goBack()
      return stateOf(context)
    },
    forward(contextId) {
      const context = contextFor(contextId)
      activeTab(context)?.view.webContents.navigationHistory.goForward()
      return stateOf(context)
    },
    reload(contextId) {
      const context = contextFor(contextId)
      activeTab(context)?.view.webContents.reload()
      return stateOf(context)
    },
    getState: (contextId) => stateOf(contextFor(contextId)),
    /** Zooms the context's active page: `in`, `out` or `reset`. */
    zoom(contextId, direction) {
      const context = contextFor(contextId)
      const tab = activeTab(context)
      if (tab) zoomTab(context, tab, direction)
      return stateOf(context)
    },
    /** The window's zoom changed: every shown view is placed again with the new factor. */
    relayout() {
      for (const context of contexts.values()) attach(context)
    },
    destroy(contextId) {
      const context = contexts.get(contextId)
      if (context) {
        // Forgotten first: a view that closes then finds no context to change.
        contexts.delete(contextId)
        for (const tab of context.tabs) {
          takeOff(tab)
          tab.view.webContents.close()
        }
      }
      if (followed === contextId) followed = null
      if (claimed === contextId) claimed = null
      return { activeTabId: null, tabs: [] }
    },
    newTab(contextId, url) {
      const context = open(contextId, { url })
      return stateOf(context)
    },
    closeTab(contextId, tabId) {
      const context = contextFor(contextId)
      const index = context.tabs.findIndex((tab) => tab.id === tabId)
      if (index >= 0) {
        const tab = leave(context, index)
        takeOff(tab)
        tab.view.webContents.close()
        attach(context)
        emit(context)
      }
      return stateOf(context)
    },
    switchTab(contextId, tabId) {
      const context = contextFor(contextId)
      if (context.tabs.some((tab) => tab.id === tabId)) context.active = tabId
      attach(context)
      emit(context)
      return stateOf(context)
    },
    /** The agent's path in the Electron days: opens an address as a tab of the conversation's browser. */
    openUrl(url, _provider, sessionId) {
      const contextId = sessionId ? `session:${sessionId}` : 'chat'
      const context = open(contextId, { url })
      const tab = activeTab(context)
      return { provider: 'builtin', browser_url: '', target_id: tab?.view.webContents.id?.toString() ?? '', tab_id: tab?.id ?? '', url: addressOf(url, search) }
    },
    /** The engine a lone word is looked up with, as the person chose it in the settings (`url` ends where the query begins). */
    setSearch(url) {
      if (typeof url === 'string' && /^https:\/\/[^\s']+$/.test(url)) search = url
    },
    /** The colours of the app's theme, for the scrollbars of the pages: `{ track, thumb }`, given again when the theme changes. */
    setLook(next) {
      if (!next || typeof next.track !== 'string' || typeof next.thumb !== 'string') return
      look = { track: next.track, thumb: next.thumb }
      for (const { tab } of everyTab()) void styleTab(tab)
    },
    /**
     * The person shares a tab of theirs with the agent, or takes it back (14.10d4c). Only a tab of their own: the agent's are the
     * agent's already. The agent sees it in its list of pages and may read and act in it, in the person's own session.
     */
    share(contextId, tabId, shared) {
      const context = contexts.get(contextId)
      const tab = context?.tabs.find((one) => one.id === tabId)
      if (!context || !tab || tab.agent) return stateOf(contextFor(contextId))
      tab.shared = Boolean(shared)
      if (!tab.shared) for (const listener of unsharedListeners) listener(tab.view.webContents)
      emit(context)
      return stateOf(context)
    },
    /** Puts every view out of sight (a dialog of the page is over where they are drawn) or back. */
    cover(over) {
      covered = Boolean(over)
      for (const context of contexts.values()) attach(context)
    }
  }
  const everyTab = () => [...contexts.values()].flatMap((context) => context.tabs.map((tab) => ({ context, tab })))

  /** The tabs as the agent's relay knows them (`cdp-relay.mjs`). */
  api.agent = {
    list: () => everyTab().filter(({ tab }) => tab.driven && !tab.view.webContents.isDestroyed()).map(({ tab }) => tab.view.webContents),
    onTab(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    open(url) {
      const context = contextFor(followed ?? 'chat')
      const web = addTab(context, url).view.webContents
      return new Promise((done, fail) => {
        web.once('dom-ready', () => done(web))
        web.once('did-stop-loading', () => done(web))
        web.once('destroyed', () => fail(new Error('the tab closed as it opened')))
      })
    },
    /** A context of the engine: a session of its own, empty, that lasts until it is disposed. */
    async createContext({ person = false } = {}) {
      contextCounter += 1
      const id = `agent-${contextCounter}`
      // The person's own session is the app's default one, which is never shut (their own tabs live in it): only the agent's tabs
      // in it are held back, by what they are (`guardLent`). Any other context is an in-memory session of its own, shut before
      // anything is opened in it: a tab never runs a moment in a session that could reach the network.
      const partition = person ? undefined : `seshat-${id}-${randomBytes(6).toString('hex')}`
      if (person) guardLent()
      else if (electronSession) await shut(electronSession.fromPartition(partition))
      agentContexts.set(id, { partition, person, tabs: new Set(), download: null, hooked: false })
      return { id }
    },
    /** A tab of the engine in `contextId`, in the panel of the conversation on screen; resolves once it has a page. */
    openIn(url, contextId) {
      const held = agentContexts.get(contextId)
      if (!held) return Promise.reject(new Error('No context with given id found'))
      const context = contextFor(followed ?? 'chat')
      const tab = addTab(context, url, held.partition)
      tab.agent = held.person ? 'signed_in' : 'private'
      const web = tab.view.webContents
      held.tabs.add(web)
      if (held.person) {
        lentTabs.add(web.id)
        web.once('destroyed', () => lentTabs.delete(web.id))
      }
      web.once('destroyed', () => held.tabs.delete(web))
      emit(context)
      return new Promise((done, fail) => {
        web.once('dom-ready', () => done(web))
        web.once('did-stop-loading', () => done(web))
        web.once('destroyed', () => fail(new Error('the tab closed as it opened')))
      })
    },
    /** Closes the tabs of a context and forgets what its session kept. */
    disposeContext(contextId) {
      const held = agentContexts.get(contextId)
      if (!held) return
      agentContexts.delete(contextId)
      for (const web of [...held.tabs]) api.agent.close(web)
      // What the person's session kept is the person's: only a session of the agent's own is emptied.
      if (!held.person) void electronSession?.fromPartition(held.partition).clearStorageData().catch(() => undefined)
    },
    /**
     * Where the downloads of a context go: `settings` is the protocol's `Browser.setDownloadBehavior` (`deny`, or
     * `allowAndName` into `downloadPath`, a file named by its id), and `notify(method, params)` tells the engine of each.
     */
    downloads(contextId, settings, notify) {
      const held = agentContexts.get(contextId)
      if (!held) return
      held.download = { behavior: settings.behavior, folder: settings.downloadPath, notify }
      const web = held.person ? electronSession?.defaultSession : electronSession?.fromPartition(held.partition)
      if (!web || held.hooked) return
      held.hooked = true
      web.on('will-download', (_event, item, contents) => {
        // A download of the person's own tabs is theirs: only the agent's tabs of their session are routed.
        if (held.person && !held.tabs.has(contents)) return
        const wanted = held.download
        if (!wanted || wanted.behavior === 'deny' || !wanted.folder) return void item.cancel()
        const guid = randomUUID()
        item.setSavePath(join(wanted.folder, guid))
        const progress = (state) => ({ guid, totalBytes: item.getTotalBytes(), receivedBytes: item.getReceivedBytes(), state })
        wanted.notify('Browser.downloadWillBegin', { guid, url: item.getURL(), suggestedFilename: item.getFilename() })
        // Told once as over: a download that is interrupted is cancelled and said so, never left for the engine to wait on.
        let over = false
        const finish = (state) => {
          if (over) return
          over = true
          wanted.notify('Browser.downloadProgress', progress(state))
        }
        item.on('updated', (_updated, state) => {
          if (state === 'interrupted') {
            item.cancel()
            finish('canceled')
          } else if (!over) {
            wanted.notify('Browser.downloadProgress', progress('inProgress'))
          }
        })
        item.once('done', (_done, state) => finish(state === 'completed' ? 'completed' : 'canceled'))
      })
    },
    /** The web contents of the tabs the person shared in `conversation`'s browser (its id, as the host names a session). */
    shared(conversation) {
      const context = contexts.get(`session:${conversation}`)
      return (context?.tabs ?? []).filter((tab) => tab.shared && tab.driven && !tab.view.webContents.isDestroyed()).map((tab) => tab.view.webContents)
    },
    /** Tells `listener(web)` when the person takes a shared tab back; returns how to stop being told. */
    onUnshared(listener) {
      unsharedListeners.add(listener)
      return () => unsharedListeners.delete(listener)
    },
    /** The agent acted on a tab: it is the agent's, and follows the conversation that browses. */
    acted(web) {
      const found = everyTab().find(({ tab }) => tab.view.webContents === web)
      if (!found) return
      agentTab = found.tab
      bring()
    },
    /**
     * Puts a tab out of sight above the others there: one wholly under another stops drawing, and the agent's calls
     * wait for its frames. A tab in its panel has nothing over it.
     */
    raise(web) {
      const window = getWindow()
      if (!window || window.isDestroyed()) return
      const found = everyTab().find(({ tab }) => tab.view.webContents === web)
      if (!found || window.contentView.children.at(-1) === found.tab.view) return
      const { context, tab } = found
      if (context.shown && context.bounds && !covered && context.active === tab.id) return
      window.contentView.addChildView(tab.view)
    },
    close(web) {
      const found = everyTab().find(({ tab }) => tab.view.webContents === web)
      if (found) api.closeTab(found.context.id, found.tab.id)
    }
  }
  return api
}
