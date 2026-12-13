// The agent's way into the browser view (23.8f): a DevTools endpoint of Studio's own, answered on Electron's debugger of
// each tab. Studio asks Chromium for no DevTools port: that one asks for no proof and shows every page of the app, the
// Studio window among them, to any program of the machine, the agent's commands included.
//
// The endpoint is behind a secret made at each start. It knows the browser view's tabs and nothing else: it answers
// itself the few calls Playwright makes of a browser (list, open and close a tab), and passes a tab's calls to that
// tab's debugger, refusing what would name another target, reach a file of the machine, or leave the tab.
import http from 'node:http'
import { randomBytes } from 'node:crypto'
import { WebSocket, WebSocketServer } from 'ws'

/** The domains of the protocol a tab's session may use; any other is refused, whatever a later Chromium adds. */
const DOMAINS = new Set([
  'Accessibility', 'Animation', 'Audits', 'CSS', 'Console', 'DOM', 'DOMDebugger', 'DOMSnapshot', 'DOMStorage', 'Debugger', 'Emulation',
  'Fetch', 'HeapProfiler', 'IO', 'Input', 'Inspector', 'Log', 'Media', 'Network', 'Overlay', 'Page', 'Performance', 'PerformanceTimeline',
  'Profiler', 'Runtime', 'Security', 'ServiceWorker', 'Storage', 'Target', 'WebAudio', 'WebAuthn'
])

/**
 * The calls that act on a tab. The server asks every tab its title at each tool, but only the one it works on is
 * navigated, sent input, captured or brought to the front.
 */
const ACTS = /^(Input\.|Page\.(navigate|navigateToHistoryEntry|reload|bringToFront|captureScreenshot)$)/

/** The addresses a tab may be sent to: a web page, never a file of the machine nor a page of the browser's own. */
export function reachable(url) {
  return typeof url === 'string' && (url === '' || url === 'about:blank' || /^(https?|data|blob):/i.test(url))
}

/**
 * Why a call of a tab's session is refused, or `null` when it is passed on. `targetId` is the tab's own, and `owns` says
 * whether a session is one of the tab's (a frame or a worker of it).
 */
export function refusal(method, params, { targetId, owns, engine = false, lent = false }) {
  const no = `${method} is not for the agent`
  const [domain] = String(method).split('.')
  if (!DOMAINS.has(domain)) return no
  // A tab's debugger can list and attach to every page of the app, the Studio window first: only what stays inside the tab.
  if (domain === 'Target') {
    if (method === 'Target.setAutoAttach') return null
    if (method === 'Target.getTargetInfo') return !params.targetId || params.targetId === targetId ? null : no
    if (method === 'Target.detachFromTarget') return !params.targetId && owns(params.sessionId) ? null : no
    return no
  }
  // A tab the person shared is theirs: it keeps its size, its agent string, its scripts and its own network. The engine does
  // not pause its requests (that would send every page the person opens through the engine), nor dress it.
  if (lent && (domain === 'Emulation' || domain === 'Fetch' || method === 'Page.addScriptToEvaluateOnNewDocument')) return no
  if (method === 'Page.navigate') return reachable(params.url) ? null : `${params.url} is not an address for the agent`
  if (method === 'Fetch.continueRequest') return params.url === undefined || reachable(params.url) ? null : no
  // A file of the machine handed to a page by its path.
  // The engine's own tools ask the person and keep to the working directory before they send a file (14.10a7, 14.10a8): its
  // profile may hand one. Playwright's may not.
  if (!engine && (method === 'DOM.setFileInputFiles' || (method === 'Input.dispatchDragEvent' && params.data?.files?.length))) return no
  if (method === 'Page.setDownloadBehavior' || method === 'Network.loadNetworkResource') return no
  return null
}

/**
 * Starts the endpoint on a free loopback port. `tabs` is the browser view: `list()` gives the web contents of the tabs
 * that can be driven, `onTab(listener)` tells of each new one and returns how to stop being told, `open(url)` makes one,
 * `close(contents)` closes it, `raise(contents)` makes one that is about to be called draw and `acted(contents)` hears
 * of a call that acts on one. `version` is `{ chrome, userAgent, v8 }`.
 * Resolves with the address to give to the agent's server, and `close()`.
 */
export function startCdpRelay({ tabs, version }) {
  const secret = randomBytes(24).toString('hex')
  const server = http.createServer((request, response) => {
    // A web page that found the port sends where it comes from; the agent's server does not.
    const asked = !request.headers.origin && (request.url ?? '').split('?')[0].replace(/\/+$/, '') === `/${secret}/json/version`
    response.writeHead(asked ? 200 : 404, { 'content-type': 'application/json' })
    response.end(
      asked
        ? JSON.stringify({
            Browser: `Chrome/${version.chrome}`,
            'Protocol-Version': '1.3',
            'User-Agent': version.userAgent,
            webSocketDebuggerUrl: `ws://127.0.0.1:${server.address().port}/${secret}/devtools`
          })
        : '{}'
    )
  })
  // Two endpoints behind the same secret: Playwright's (`/devtools`, tabs of the app as they are) and the engine's (`/engine`,
  // contexts of its own, 14.10d). A page that found the port sends where it comes from; the agent's programs do not.
  const playwright = new WebSocketServer({ noServer: true })
  const engine = new WebSocketServer({ noServer: true })
  // One client at a time on each: a tab has one debugger. A new one takes the place of the last.
  const current = { playwright: null, engine: null }
  server.on('upgrade', (request, socket, head) => {
    const path = (request.url ?? '').split('?')[0]
    const profile = path === `/${secret}/devtools` ? 'playwright' : path === `/${secret}/engine` ? 'engine' : null
    if (!profile || request.headers.origin) {
      socket.destroy()
      return
    }
    ;(profile === 'engine' ? engine : playwright).handleUpgrade(request, socket, head, (ws) => {
      current[profile]?.end()
      current[profile] = serve(ws, tabs, version, profile === 'engine')
    })
  })
  return new Promise((done, fail) => {
    server.once('error', fail)
    server.listen(0, '127.0.0.1', () =>
      done({
        url: `http://127.0.0.1:${server.address().port}/${secret}`,
        /** The engine's endpoint: a WebSocket, behind the same secret. */
        engineUrl: `ws://127.0.0.1:${server.address().port}/${secret}/engine`,
        close: () => {
          current.playwright?.end()
          current.engine?.end()
          playwright.close()
          engine.close()
          server.close()
        }
      })
    )
  })
}

/** How often a tab is asked to draw while its picture is taken, and the longest it is. */
const DRAW_EVERY_MS = 100
const DRAW_AT_MOST_MS = 30_000

/**
 * Runs `picture`, a capture of a tab, while the tab is made to draw: one the panel does not show may draw no new frame by
 * itself, and the capture waits for one. Electron's own capture asks for it, again until the picture is there.
 */
async function drawing(contents, picture) {
  const ask = () => void contents.capturePage?.().catch(() => undefined)
  ask()
  const again = setInterval(ask, DRAW_EVERY_MS)
  const enough = setTimeout(() => clearInterval(again), DRAW_AT_MOST_MS)
  try {
    return await picture()
  } finally {
    clearInterval(again)
    clearTimeout(enough)
  }
}

/** One client's connection: the tabs it was told of and their sessions. */
function serve(socket, tabs, version, engine = false) {
  /** The tabs attached, by their web contents, as promises: a tab is attached once however often it is asked. */
  const attached = new Map()
  /** Session id to `{ tab, child }`: `child` is set for a frame or a worker of the tab. */
  const sessions = new Map()
  let autoAttach = false
  let ended = false
  /** The engine's contexts of this client (id to the tabs opened in it): it is given those tabs and no other. */
  const owned = new Map()
  /** The person's own tabs this client was told of, because the person shared them (14.10d4c). */
  const lent = new Set()
  const ownsTab = (contents) => lent.has(contents) || [...owned.values()].some((set) => set.has(contents))
  const send = (message) => socket.readyState === WebSocket.OPEN && socket.send(JSON.stringify(message))

  function forget(tab) {
    for (const [id, one] of sessions) if (one.tab === tab) sessions.delete(id)
    attached.delete(tab.contents)
    // A tab that is gone took its debugger and its listeners with it.
    if (tab.contents.isDestroyed()) return
    tab.contents.debugger.removeListener('message', tab.onMessage)
    tab.contents.debugger.removeListener('detach', tab.onDetach)
    tab.contents.removeListener('destroyed', tab.onDetach)
  }

  /** Gives the tab's debugger back. */
  function release(tab) {
    forget(tab)
    if (!tab.contents.isDestroyed() && tab.contents.debugger.isAttached()) tab.contents.debugger.detach()
  }

  async function attach(contents) {
    contents.debugger.attach('1.3')
    const tab = { contents, session: randomBytes(16).toString('hex').toUpperCase() }
    tab.onMessage = (_event, method, params, sessionId) => {
      if (method === 'Target.attachedToTarget') sessions.set(params.sessionId, { tab, child: params.sessionId })
      if (method === 'Target.detachedFromTarget') sessions.delete(params.sessionId)
      send({ method, params, sessionId: sessionId || tab.session })
    }
    // The tab is closed, or its debugger taken (its DevTools opened): said once.
    tab.onDetach = () => {
      if (!sessions.has(tab.session)) return
      forget(tab)
      send({ method: 'Target.detachedFromTarget', params: { sessionId: tab.session, targetId: tab.targetId } })
    }
    contents.debugger.on('message', tab.onMessage)
    contents.debugger.on('detach', tab.onDetach)
    contents.once('destroyed', tab.onDetach)
    sessions.set(tab.session, { tab, child: undefined })
    let targetInfo
    try {
      targetInfo = (await contents.debugger.sendCommand('Target.getTargetInfo')).targetInfo
    } catch (error) {
      release(tab)
      throw error
    }
    tab.targetId = targetInfo.targetId
    send({
      method: 'Target.attachedToTarget',
      params: { sessionId: tab.session, targetInfo: { ...targetInfo, browserContextId: 'seshat', attached: true }, waitingForDebugger: false }
    })
    return tab
  }

  /** The tab of `contents`, attached and told to the client; `null` when it cannot be (it just went). */
  function announce(contents) {
    if (ended || contents.isDestroyed()) return Promise.resolve(null)
    // The engine is given the tabs it opened in its own contexts, never the person's.
    if (engine && !ownsTab(contents)) return Promise.resolve(null)
    let one = attached.get(contents)
    if (!one) {
      one = attach(contents).catch(() => {
        attached.delete(contents)
        return null
      })
      attached.set(contents, one)
    }
    return one
  }

  const stopListening = tabs.onTab((contents) => {
    if (autoAttach) void announce(contents)
  })
  // A tab the person takes back is given back at once: its debugger, its session, and the engine is told it is gone.
  const stopUnshared = tabs.onUnshared?.(async (contents) => {
    if (!lent.delete(contents)) return
    const tab = await attached.get(contents)
    if (!tab) return
    const sessionId = tab.session
    release(tab)
    send({ method: 'Target.detachedFromTarget', params: { sessionId, targetId: tab.targetId } })
  })

  const byTarget = async (targetId) => (await Promise.all(attached.values())).find((tab) => tab?.targetId === targetId)

  /** The calls made of the browser itself, answered here. */
  async function browser(method, params) {
    switch (method) {
      case 'Browser.getVersion':
        return { protocolVersion: '1.3', product: `Chrome/${version.chrome}`, revision: '', userAgent: version.userAgent, jsVersion: version.v8 }
      // Nothing of the window or of its downloads is the agent's to set.
      case 'Browser.setWindowBounds':
      case 'Browser.close':
      case 'Target.activateTarget':
        return {}
      case 'Browser.getWindowForTarget':
        return { windowId: 1, bounds: { left: 0, top: 0, width: 1280, height: 800, windowState: 'normal' } }
      case 'Target.getTargetInfo':
        if (params.targetId) break
        return { targetInfo: { targetId: 'seshat-browser', type: 'browser', title: '', url: '', attached: true, canAccessOpener: false } }
      case 'Target.getTargets': {
        // The tabs the person shared with this conversation, and no other of theirs: the engine asks with the conversation's id.
        if (!engine) break
        const shared = tabs.shared?.(String(params.seshatConversation ?? '')) ?? []
        const told = []
        for (const contents of shared) {
          lent.add(contents)
          const tab = await announce(contents)
          if (tab) told.push({ targetId: tab.targetId, type: 'page', title: contents.getTitle?.() ?? '', url: contents.getURL?.() ?? '', attached: true, browserContextId: 'shared' })
        }
        return { targetInfos: told }
      }
      case 'Target.createBrowserContext': {
        if (!engine) break
        // `seshatSession: 'person'` asks for the person's own signed-in session instead of an empty one of the agent's: the
        // engine asks it only once the person has said yes (14.10d4b), and its tabs are marked as lent.
        const { id } = await tabs.createContext({ person: params.seshatSession === 'person' })
        owned.set(id, new Set())
        return { browserContextId: id }
      }
      case 'Target.disposeBrowserContext': {
        if (!engine || !owned.has(params.browserContextId)) break
        const gone = owned.get(params.browserContextId)
        owned.delete(params.browserContextId)
        for (const contents of gone) {
          const tab = await attached.get(contents)
          if (tab) release(tab)
        }
        tabs.disposeContext(params.browserContextId)
        return {}
      }
      case 'Target.attachToTarget': {
        if (!engine) break
        const tab = await byTarget(params.targetId)
        if (!tab) throw new Error('No target with given id found')
        return { sessionId: tab.session }
      }
      case 'Browser.setDownloadBehavior':
        if (engine && params.browserContextId) {
          if (!owned.has(params.browserContextId)) throw new Error('No context with given id found')
          tabs.downloads(params.browserContextId, params, (method, event) => send({ method, params: event }))
          return {}
        }
        return {}
      case 'Target.setAutoAttach':
        // The engine asks for its sessions itself (`attachToTarget`): nothing of the person's is announced to it.
        if (engine) return {}
        autoAttach = Boolean(params.autoAttach)
        if (autoAttach) await Promise.all(tabs.list().map(announce))
        return {}
      case 'Target.createTarget': {
        if (!reachable(params.url ?? '')) throw new Error(`${params.url} is not an address for the agent`)
        if (engine) {
          const set = owned.get(params.browserContextId)
          if (!set) throw new Error('the engine opens its tabs in a context of its own: create one first')
          const contents = await tabs.openIn(params.url ?? '', params.browserContextId)
          set.add(contents)
          const tab = await announce(contents)
          if (!tab) throw new Error('the tab could not be opened')
          return { targetId: tab.targetId }
        }
        const tab = await announce(await tabs.open(params.url ?? ''))
        if (!tab) throw new Error('the tab could not be opened')
        return { targetId: tab.targetId }
      }
      case 'Target.closeTarget': {
        const tab = await byTarget(params.targetId)
        if (!tab) throw new Error('No target with given id found')
        for (const set of owned.values()) set.delete(tab.contents)
        tabs.close(tab.contents)
        return { success: true }
      }
      default:
        break
    }
    throw new Error(`${method} is not for the agent`)
  }

  async function call(method, params, sessionId) {
    if (!sessionId) return browser(method, params)
    const one = sessions.get(sessionId)
    if (!one) throw new Error('Session with given id not found.')
    const why = refusal(method, params, { targetId: one.tab.targetId, owns: (id) => sessions.get(id)?.tab === one.tab, engine, lent: lent.has(one.tab.contents) })
    if (why) throw new Error(why)
    if (ACTS.test(method)) tabs.acted?.(one.tab.contents)
    // The tab the agent calls draws: it is put above the others out of sight.
    tabs.raise?.(one.tab.contents)
    const passed = () => one.tab.contents.debugger.sendCommand(method, params, one.child)
    return method === 'Page.captureScreenshot' ? drawing(one.tab.contents, passed) : passed()
  }

  socket.on('message', async (data) => {
    let message
    try {
      message = JSON.parse(data.toString())
    } catch {
      return
    }
    const { id, method, params = {}, sessionId } = message ?? {}
    if (typeof id !== 'number' || typeof method !== 'string') return
    try {
      send({ id, sessionId, result: await call(method, params, sessionId) })
    } catch (error) {
      send({ id, sessionId, error: { code: -32000, message: String(error?.message ?? error) } })
    }
  })

  function end() {
    if (ended) return
    ended = true
    stopListening()
    stopUnshared?.()
    // The sessions first, so that giving a debugger back says nothing to a client that is going.
    const going = new Set([...sessions.values()].map((one) => one.tab))
    sessions.clear()
    for (const tab of going) release(tab)
    attached.clear()
    for (const id of owned.keys()) tabs.disposeContext(id)
    owned.clear()
    socket.close()
  }
  socket.on('close', end)
  socket.on('error', end)
  return { end }
}
