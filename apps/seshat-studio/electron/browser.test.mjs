// The browser view with views and a window that stand for Electron's: where each tab is, and which conversation a tab
// the agent opens goes to.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { createBrowser, scrollbarCss, DEFAULT_SEARCH } from './browser.mjs'

/** What a session of Electron answers to `shut`: it only takes what it is given. */
function shutting(one) {
  one.setProxy = async () => undefined
  one.setPermissionRequestHandler = () => undefined
  one.setPermissionCheckHandler = () => undefined
  one.webRequest = { onBeforeRequest: () => undefined }
  return one
}

class FakeView {
  constructor(options) {
    this.options = options
    const web = new EventEmitter()
    let url = ''
    let destroyed = false
    Object.assign(web, {
      loadURL: (next) => {
        url = next
        queueMicrotask(() => web.emit('dom-ready'))
        return Promise.resolve()
      },
      getURL: () => url,
      inserted: [],
      removed: [],
      insertCSS: async (css) => {
        web.inserted.push(css)
        return `css-${web.inserted.length}`
      },
      removeInsertedCSS: async (key) => {
        web.removed.push(key)
      },
      getTitle: () => 'A page',
      isLoading: () => false,
      isDestroyed: () => destroyed,
      close: () => {
        destroyed = true
        web.emit('destroyed')
      },
      // Kept, for a test to ask for a window as a page does.
      setWindowOpenHandler: (handler) => {
        web.openWindow = handler
      },
      getZoomFactor: () => 1,
      setZoomFactor: () => undefined,
      navigationHistory: { canGoBack: () => false, canGoForward: () => false, goBack: () => undefined, goForward: () => undefined }
    })
    this.webContents = web
    this.bounds = { x: 0, y: 0, width: 0, height: 0 }
  }
  setBounds(bounds) {
    this.bounds = bounds
  }
}

const SIZE = { width: 1400, height: 900 }
const PANEL = { x: 800, y: 40, width: 600, height: 860 }

function fakeBrowser() {
  const children = []
  const window = {
    isDestroyed: () => false,
    getContentBounds: () => ({ x: 100, y: 100, ...SIZE }),
    webContents: { getZoomFactor: () => 1 },
    contentView: {
      children,
      // As Electron: a view added again goes above the others.
      addChildView: (view) => {
        const at = children.indexOf(view)
        if (at >= 0) children.splice(at, 1)
        children.push(view)
      },
      removeChildView: (view) => {
        const at = children.indexOf(view)
        if (at >= 0) children.splice(at, 1)
      }
    }
  }
  // What the page is told.
  const told = []
  const browser = createBrowser({ window: () => window, send: (_channel, state) => told.push(state.contextId), View: FakeView })
  return { browser, children, told }
}

/** How much of a view the window shows, in pixels. */
function seen({ bounds }) {
  const along = (start, length, room) => Math.max(0, Math.min(start + length, room) - Math.max(start, 0))
  return along(bounds.x, bounds.width, SIZE.width) * along(bounds.y, bounds.height, SIZE.height)
}

/** A tab that is kept drawing and out of sight: on the window by one pixel, at the size given. */
function assertTucked(view, { width, height }, children) {
  assert.ok(children.includes(view), 'it stays on the window')
  assert.equal(seen(view), 1)
  assert.deepEqual([view.bounds.width, view.bounds.height], [width, height])
}

const viewOf = (browser, children, contents) => children.find((view) => view.webContents === contents)

test('a tab the agent opens, no panel ever shown, is on the window at its size, one pixel of it seen', async () => {
  const { browser, children } = fakeBrowser()
  const contents = await browser.agent.open('https://example.test/')
  assert.equal(children.length, 1)
  assertTucked(viewOf(browser, children, contents), SIZE, children)
})

test('the panel shows its active tab in its place; every other tab stays, at the panel size, one pixel of it seen', () => {
  const { browser, children } = fakeBrowser()
  browser.show('session:a', PANEL)
  const [first] = children
  assert.deepEqual(first.bounds, PANEL)
  browser.newTab('session:a', 'https://example.test/')
  const second = children.find((view) => view !== first)
  assert.deepEqual(second.bounds, PANEL)
  assertTucked(first, PANEL, children)
  browser.hide('session:a')
  assertTucked(first, PANEL, children)
  assertTucked(second, PANEL, children)
  browser.show('session:b', PANEL)
  assert.equal(children.filter((view) => seen(view) > 1).length, 1, 'the other conversation alone is seen')
})

test('a dialog over the page tucks the shown tab, and its end puts it back', () => {
  const { browser, children } = fakeBrowser()
  browser.show('session:a', PANEL)
  const [tab] = children
  browser.cover(true)
  assertTucked(tab, PANEL, children)
  // Shown or sized while the dialog is up, it stays under it.
  browser.setBounds('session:a', PANEL)
  assertTucked(tab, PANEL, children)
  browser.cover(false)
  assert.deepEqual(tab.bounds, PANEL)
})

test('of the tabs out of sight, the one the agent calls is put above the others; one in its panel is left', () => {
  const { browser, children } = fakeBrowser()
  browser.show('session:a', PANEL)
  browser.newTab('session:a')
  browser.newTab('session:a')
  browser.hide('session:a')
  const [first, second, third] = [...children]
  const order = () => children.map((view) => [first, second, third].indexOf(view))
  assert.deepEqual(order(), [0, 1, 2])
  browser.agent.raise(first.webContents)
  assert.deepEqual(order(), [1, 2, 0])
  assertTucked(first, PANEL, children)
  // Sized or shown again, each keeps its place among them.
  browser.setBounds('session:a', PANEL)
  assert.deepEqual(order(), [1, 2, 0])
  // The tab in its panel has nothing over it: it is not moved.
  browser.show('session:a', PANEL)
  const before = order()
  browser.agent.raise(third.webContents)
  assert.deepEqual(order(), before)
  browser.agent.raise({})
  assert.deepEqual(order(), before)
})

const urls = (browser, id) => browser.getState(id).tabs.map((tab) => tab.url)

test('the tab the agent acts on follows the conversation that browses, and is the one shown there', async () => {
  const { browser, children, told } = fakeBrowser()
  browser.follow('session:a')
  const first = await browser.agent.open('https://example.test/first')
  const second = await browser.agent.open('https://example.test/second')
  browser.agent.acted(first)
  // Nothing moves while no conversation browses.
  assert.deepEqual(urls(browser, 'session:a'), ['https://example.test/first', 'https://example.test/second'])
  told.length = 0
  browser.claim('session:b')
  assert.deepEqual(urls(browser, 'session:b'), ['https://example.test/first'])
  assert.deepEqual(urls(browser, 'session:a'), ['https://example.test/second'])
  assert.deepEqual(told, ['session:a', 'session:b'], 'both are told')
  // The agent's calls on a tab already there say nothing: it makes one at each move of the mouse.
  browser.agent.acted(first)
  assert.equal(told.length, 2)
  // The panel of the conversation shows it, in its place, with no new tab beside it.
  const shown = browser.show('session:b', PANEL)
  assert.deepEqual(shown.tabs.map((tab) => tab.url), ['https://example.test/first'])
  assert.deepEqual(viewOf(browser, children, first).bounds, PANEL)
  // The agent goes to another tab while the conversation browses: that one comes too, and is shown.
  browser.agent.acted(second)
  assert.deepEqual(urls(browser, 'session:b'), ['https://example.test/first', 'https://example.test/second'])
  assert.deepEqual(urls(browser, 'session:a'), [])
  assert.deepEqual(viewOf(browser, children, second).bounds, PANEL)
  assertTucked(viewOf(browser, children, first), PANEL, children)
  // Shown again in the panel it was already in.
  browser.agent.acted(first)
  assert.deepEqual(viewOf(browser, children, first).bounds, PANEL)
  assert.equal(urls(browser, 'session:b').length, 2)
})

test('a panel the tab leaves shows the next tab of its conversation in its place', async () => {
  const { browser, children } = fakeBrowser()
  browser.follow('session:a')
  const staying = await browser.agent.open('https://example.test/stays')
  const leaving = await browser.agent.open('https://example.test/leaves')
  browser.show('session:a', PANEL)
  browser.agent.acted(leaving)
  browser.claim('session:b')
  assert.deepEqual(viewOf(browser, children, staying).bounds, PANEL)
  assertTucked(viewOf(browser, children, leaving), SIZE, children)
})

test('once no conversation browses, the tab stays where it is', async () => {
  const { browser } = fakeBrowser()
  browser.follow('session:a')
  const tab = await browser.agent.open('https://example.test/first')
  browser.claim('session:b')
  browser.agent.acted(tab)
  browser.claim(null)
  browser.follow('session:c')
  browser.agent.acted(tab)
  assert.deepEqual(urls(browser, 'session:b'), ['https://example.test/first'])
  assert.deepEqual(urls(browser, 'session:c'), [])
})

test('a tab that moved answers to its new conversation: it reports there, opens its links there and closes there', async () => {
  const { browser, children, told } = fakeBrowser()
  browser.follow('session:a')
  const tab = await browser.agent.open('https://example.test/first')
  browser.agent.acted(tab)
  browser.claim('session:b')
  told.length = 0
  tab.emit('page-title-updated')
  assert.deepEqual(told, ['session:b'])
  tab.openWindow({ url: 'https://example.test/linked' })
  await Promise.resolve()
  assert.deepEqual(urls(browser, 'session:b'), ['https://example.test/first', 'https://example.test/linked'])
  assert.deepEqual(urls(browser, 'session:a'), [])
  browser.closeTab('session:b', browser.getState('session:b').tabs[1].id)
  tab.close()
  assert.deepEqual(urls(browser, 'session:b'), [])
  assert.equal(children.length, 0)
  // A tab gone is no longer the agent's: nothing comes with the next conversation, nor leaves with it.
  await browser.agent.open('https://example.test/stays')
  browser.claim('session:c')
  assert.deepEqual(urls(browser, 'session:c'), [])
  assert.deepEqual(urls(browser, 'session:a'), ['https://example.test/stays'])
  // The same of a tab the person closes.
  browser.claim(null)
  const closed = await browser.agent.open('https://example.test/closed')
  browser.agent.acted(closed)
  browser.closeTab('session:a', browser.getState('session:a').tabs[1].id)
  browser.claim('session:c')
  assert.deepEqual(urls(browser, 'session:c'), [])
  assert.deepEqual(urls(browser, 'session:a'), ['https://example.test/stays'])
  // Nor does a conversation that is gone claim anything.
  const other = await browser.agent.open('https://example.test/other')
  browser.agent.acted(other)
  browser.claim('session:d')
  browser.destroy('session:d')
  const last = await browser.agent.open('https://example.test/last')
  browser.agent.acted(last)
  assert.deepEqual(urls(browser, 'session:d'), [])
})

test('a tab that goes leaves the window, however it goes', async () => {
  const { browser, children } = fakeBrowser()
  browser.show('session:a', PANEL)
  browser.newTab('session:a')
  browser.hide('session:a')
  const [first, second] = browser.show('session:a', PANEL).tabs
  browser.closeTab('session:a', first.id)
  assert.equal(children.length, 1)
  children[0].webContents.close()
  assert.equal(children.length, 0, 'a page that closes itself')
  assert.ok(second)
  await browser.agent.open('https://example.test/')
  browser.destroy('session:a')
  assert.equal(children.length, 0, 'its conversation destroyed')
})

test('a tab the agent opens goes to the conversation on screen, its panel open or not', async () => {
  const { browser } = fakeBrowser()
  browser.follow('session:a')
  await browser.agent.open('https://example.test/a')
  assert.deepEqual(browser.getState('session:a').tabs.map((tab) => tab.url), ['https://example.test/a'])
  assert.deepEqual(browser.getState('chat').tabs, [])
  // The panel shown last is followed no longer once another conversation is on screen.
  browser.show('session:a', PANEL)
  browser.hide('session:a')
  browser.follow('session:b')
  await browser.agent.open('https://example.test/b')
  assert.deepEqual(browser.getState('session:b').tabs.map((tab) => tab.url), ['https://example.test/b'])
  // A conversation whose browser is gone is not made again by the agent.
  browser.destroy('session:b')
  await browser.agent.open('https://example.test/c')
  assert.deepEqual(browser.getState('session:b').tabs, [])
  assert.deepEqual(browser.getState('chat').tabs.map((tab) => tab.url), ['https://example.test/c'])
})

test("the engine's tabs sit in the conversation on screen, each context in a session of its own", async () => {
  const views = []
  class Recording extends FakeView {
    constructor(options) {
      super(options)
      views.push(this)
    }
  }
  const sessions = new Map()
  const electronSession = {
    fromPartition: (name) => {
      if (!sessions.has(name)) {
        const one = shutting(Object.assign(new EventEmitter(), { cleared: false }))
        one.clearStorageData = async () => {
          one.cleared = true
        }
        sessions.set(name, one)
      }
      return sessions.get(name)
    }
  }
  const window = {
    isDestroyed: () => false,
    contentView: { children: [], addChildView(v) { this.children.push(v) }, removeChildView() {} },
    getContentBounds: () => ({ width: 800, height: 600 }),
    webContents: { getZoomFactor: () => 1 }
  }
  const browser = createBrowser({ window: () => window, send: () => undefined, View: Recording, session: electronSession })
  browser.show('chat-a', { x: 0, y: 0, width: 400, height: 300 })
  const first = await browser.agent.createContext()
  const second = await browser.agent.createContext()
  assert.notEqual(first.id, second.id)
  const a = await browser.agent.openIn('https://example.test/a', first.id)
  const b = await browser.agent.openIn('https://example.test/b', second.id)
  const partitions = views.map((view) => view.options.webPreferences.partition).filter(Boolean)
  assert.equal(partitions.length, 2)
  assert.notEqual(partitions[0], partitions[1])
  assert.ok(partitions.every((name) => !name.startsWith('persist:')), 'in memory: nothing of it lasts')
  assert.equal(views[0].options.webPreferences.partition, undefined, "the person's tab is in the app's own session")
  assert.ok(views.every((view) => view.options.webPreferences.backgroundThrottling === false), 'no tab is throttled when covered')
  assert.equal(browser.getState('chat-a').tabs.length, 3, "the agent's tabs are in the panel of the conversation on screen")
  await assert.rejects(browser.agent.openIn('https://example.test/', 'nope'), /No context/)
  browser.agent.disposeContext(first.id)
  assert.equal(a.isDestroyed(), true)
  assert.equal(b.isDestroyed(), false)
  assert.equal(sessions.get(partitions[0]).cleared, true)
  assert.equal(sessions.get(partitions[1])?.cleared ?? false, false)

  const told = []
  browser.agent.downloads(second.id, { behavior: 'allowAndName', downloadPath: 'C:/dl' }, (method, params) => told.push([method, params.state ?? params.suggestedFilename]))
  const item = Object.assign(new EventEmitter(), {
    saved: null,
    cancelled: false,
    setSavePath(p) { this.saved = p },
    cancel() { this.cancelled = true },
    getURL: () => 'https://example.test/f',
    getFilename: () => 'f.csv',
    getTotalBytes: () => 10,
    getReceivedBytes: () => 10
  })
  sessions.get(partitions[1]).emit('will-download', {}, item)
  assert.match(item.saved, /^C:[\\/]dl[\\/][0-9a-f-]{36}$/)
  item.emit('done', {}, 'completed')
  assert.deepEqual(told, [['Browser.downloadWillBegin', 'f.csv'], ['Browser.downloadProgress', 'completed']])
  browser.agent.downloads(second.id, { behavior: 'deny' }, () => undefined)
  const refused = Object.assign(new EventEmitter(), { cancelled: false, cancel() { this.cancelled = true } })
  sessions.get(partitions[1]).emit('will-download', {}, refused)
  assert.equal(refused.cancelled, true)
})

test('a download that is interrupted is cancelled and said so once', async () => {
  const sessions = new Map()
  const electronSession = { fromPartition: (name) => (sessions.get(name) ?? (sessions.set(name, shutting(new EventEmitter())), sessions.get(name))) }
  const window = { isDestroyed: () => false, contentView: { children: [], addChildView() {}, removeChildView() {} }, getContentBounds: () => ({ width: 1, height: 1 }), webContents: { getZoomFactor: () => 1 } }
  const browser = createBrowser({ window: () => window, send: () => undefined, View: FakeView, session: electronSession })
  const { id } = await browser.agent.createContext()
  const told = []
  browser.agent.downloads(id, { behavior: 'allowAndName', downloadPath: 'C:/dl' }, (method, params) => told.push(params.state ?? method))
  const item = Object.assign(new EventEmitter(), {
    cancelled: false,
    setSavePath() {},
    cancel() { this.cancelled = true },
    getURL: () => 'https://example.test/f',
    getFilename: () => 'f',
    getTotalBytes: () => 0,
    getReceivedBytes: () => 0
  })
  sessions.values().next().value.emit('will-download', {}, item)
  item.emit('updated', {}, 'interrupted')
  item.emit('done', {}, 'interrupted')
  assert.equal(item.cancelled, true)
  assert.deepEqual(told, ['Browser.downloadWillBegin', 'canceled'])
})

test("an agent context's session is shut: every address goes to a proxy that is not there, and the page may ask for nothing", async () => {
  const sessions = new Map()
  const electronSession = {
    fromPartition: (name) => {
      if (!sessions.has(name)) {
        const one = { proxy: null, permissions: null, checks: null, blocked: null }
        one.setProxy = async (config) => {
          one.proxy = config
        }
        one.setPermissionRequestHandler = (handler) => {
          one.permissions = handler
        }
        one.setPermissionCheckHandler = (handler) => {
          one.checks = handler
        }
        one.webRequest = { onBeforeRequest: (filter, handler) => (one.blocked = { filter, handler }) }
        sessions.set(name, one)
      }
      return sessions.get(name)
    }
  }
  const window = { isDestroyed: () => false, contentView: { children: [], addChildView() {}, removeChildView() {} }, getContentBounds: () => ({ width: 1, height: 1 }), webContents: { getZoomFactor: () => 1 } }
  const browser = createBrowser({ window: () => window, send: () => undefined, View: FakeView, session: electronSession })
  await browser.agent.createContext()
  const [one] = [...sessions.values()]
  assert.equal(sessions.size, 1)
  assert.deepEqual(one.proxy, { mode: 'fixed_servers', proxyRules: 'http://127.0.0.1:9', proxyBypassRules: '<-loopback>' })
  let granted = 'unset'
  one.permissions({}, 'geolocation', (answer) => (granted = answer))
  assert.equal(granted, false)
  assert.equal(one.checks({}, 'notifications'), false)
  const cancelled = []
  for (const url of ['ws://a.test/', 'wss://a.test/', 'ftp://a.test/', 'file://x/y']) {
    assert.ok(one.blocked.filter.urls.some((pattern) => pattern.split(':')[0] === url.split(':')[0]), url)
  }
  one.blocked.handler({ url: 'ws://a.test/' }, (answer) => cancelled.push(answer))
  assert.deepEqual(cancelled, [{ cancel: true }])
})

test("the person's own session is lent to the agent's tabs only: marked, held back, never emptied, its downloads and the person's kept apart", async () => {
  const views = []
  class Recording extends FakeView {
    constructor(options) {
      super(options)
      views.push(this)
      this.webContents.id = views.length
    }
  }
  const handlers = { request: null }
  const defaultSession = shutting(Object.assign(new EventEmitter(), { cleared: false }))
  defaultSession.webRequest.onBeforeRequest = (filter, handler) => {
    handlers.request = { filter, handler }
  }
  defaultSession.clearStorageData = async () => {
    defaultSession.cleared = true
  }
  const electronSession = { defaultSession, fromPartition: () => shutting(new EventEmitter()) }
  const window = { isDestroyed: () => false, contentView: { children: [], addChildView() {}, removeChildView() {} }, getContentBounds: () => ({ width: 1, height: 1 }), webContents: { getZoomFactor: () => 1 } }
  const browser = createBrowser({ window: () => window, send: () => undefined, View: Recording, session: electronSession })
  browser.show('chat', { x: 0, y: 0, width: 400, height: 300 })
  const lent = await browser.agent.createContext({ person: true })
  const own = await browser.agent.createContext()
  const a = await browser.agent.openIn('https://example.test/a', lent.id)
  await browser.agent.openIn('https://example.test/b', own.id)
  // In the app's own session, not in a partition; and the other one is in a partition.
  assert.equal(views[1].options.webPreferences.partition, undefined)
  assert.ok(views[2].options.webPreferences.partition)
  // The panel is told whose each tab is.
  assert.deepEqual(browser.getState('chat').tabs.map((tab) => tab.agent), [undefined, 'signed_in', 'private'])
  // Only the agent's tab of that session is held back from sockets and files; the person's own tab is not.
  const verdicts = []
  handlers.request.handler({ webContentsId: a.id, url: 'ws://x/' }, (answer) => verdicts.push(answer))
  handlers.request.handler({ webContentsId: views[0].webContents.id, url: 'ws://x/' }, (answer) => verdicts.push(answer))
  assert.deepEqual(verdicts, [{ cancel: true }, { cancel: false }])
  // A download of the person's own tab is left to them; one of the lent tab is routed.
  const told = []
  browser.agent.downloads(lent.id, { behavior: 'allowAndName', downloadPath: 'C:/dl' }, (method) => told.push(method))
  const item = () =>
    Object.assign(new EventEmitter(), { saved: null, setSavePath(p) { this.saved = p }, cancel() {}, getURL: () => 'u', getFilename: () => 'f', getTotalBytes: () => 1, getReceivedBytes: () => 1 })
  const theirs = item()
  defaultSession.emit('will-download', {}, theirs, views[0].webContents)
  assert.equal(theirs.saved, null)
  const lentItem = item()
  defaultSession.emit('will-download', {}, lentItem, a)
  assert.ok(lentItem.saved)
  assert.deepEqual(told, ['Browser.downloadWillBegin'])
  // Giving the session back closes the agent's tabs and keeps everything of the person's.
  browser.agent.disposeContext(lent.id)
  assert.equal(a.isDestroyed(), true)
  assert.equal(defaultSession.cleared, false)
})

function plainBrowser() {
  const views = []
  class Recording extends FakeView {
    constructor(options) {
      super(options)
      views.push(this)
    }
  }
  const window = { isDestroyed: () => false, contentView: { children: [], addChildView() {}, removeChildView() {} }, getContentBounds: () => ({ width: 1, height: 1 }), webContents: { getZoomFactor: () => 1 } }
  return { views, browser: createBrowser({ window: () => window, send: () => undefined, View: Recording }) }
}

test("a lone word goes to the engine the person chose, in the address bar and in a new tab, and to the host's first until then", async () => {
  const { views, browser } = plainBrowser()
  browser.show('chat', { x: 0, y: 0, width: 400, height: 300 })
  browser.navigate('chat', 'llm')
  assert.equal(views[0].webContents.getURL(), `${DEFAULT_SEARCH}llm`, 'before the app says: the host\'s first engine, not another')
  browser.setSearch('https://www.google.com/search?q=')
  browser.navigate('chat', 'how to rust')
  assert.equal(views[0].webContents.getURL(), 'https://www.google.com/search?q=how%20to%20rust')
  browser.navigate('chat', 'example.com')
  assert.equal(views[0].webContents.getURL(), 'https://example.com')
  // What is not an address of the web is not taken for an engine.
  for (const bad of ['javascript:alert(1)', 'https://x.test/q=\'; alert(1); \'', 42, null, 'http://not-https.test/?q=']) browser.setSearch(bad)
  browser.navigate('chat', 'again')
  assert.equal(views[0].webContents.getURL(), 'https://www.google.com/search?q=again')
  // A tab opened now has a page whose search box goes to that engine.
  browser.newTab('chat')
  const page = decodeURIComponent(views.at(-1).webContents.getURL())
  assert.ok(page.includes("const SEARCH = 'https://www.google.com/search?q='"), 'the new tab page names the engine')
  assert.ok(!page.includes('duckduckgo.com/?q='), 'and no other')
  assert.equal(browser.getState('chat').tabs.at(-1).label, 'New tab')
})

test("the pages are given thin scrollbars in the app's colours, again when the theme changes", async () => {
  const { views, browser } = plainBrowser()
  browser.show('chat', { x: 0, y: 0, width: 400, height: 300 })
  const web = views[0].webContents
  await new Promise((later) => setTimeout(later, 5))
  assert.equal(web.inserted.length, 0, 'nothing before the app has said its colours')
  browser.setLook({ track: '#2a2d33', thumb: '#4d525c' })
  await new Promise((later) => setTimeout(later, 5))
  assert.equal(web.inserted.length, 1)
  assert.ok(web.inserted[0].includes('#2a2d33') && web.inserted[0].includes('#4d525c') && web.inserted[0].includes('7px'), web.inserted[0])
  // The theme changes: what was inserted is taken away and the new colours put.
  browser.setLook({ track: '#fbfcfd', thumb: '#d5dce6' })
  await new Promise((later) => setTimeout(later, 5))
  assert.deepEqual(web.removed, ['css-1'])
  assert.ok(web.inserted[1].includes('#fbfcfd'))
  // A page that loads next is dressed too, and nothing a page-chosen string could do reaches the sheet.
  web.emit('dom-ready')
  await new Promise((later) => setTimeout(later, 5))
  assert.equal(web.inserted.length, 3)
  const css = scrollbarCss({ track: 'red; } body { display: none', thumb: '#000' })
  assert.ok(!css.includes('display: none') && !css.includes('}  body'), css)
  browser.setLook({ track: 1, thumb: null })
  assert.equal(web.inserted.length, 3, 'a look that is not colours changes nothing')
})

test("a tab the person shares is the agent's to read and act in, for its own conversation only, until they take it back", async () => {
  const views = []
  class Recording extends FakeView {
    constructor(options) {
      super(options)
      views.push(this)
    }
  }
  const window = { isDestroyed: () => false, contentView: { children: [], addChildView() {}, removeChildView() {} }, getContentBounds: () => ({ width: 1, height: 1 }), webContents: { getZoomFactor: () => 1 } }
  const browser = createBrowser({ window: () => window, send: () => undefined, View: Recording, session: { defaultSession: shutting(new EventEmitter()), fromPartition: () => shutting(new EventEmitter()) } })
  browser.show('session:one', { x: 0, y: 0, width: 1, height: 1 })
  browser.show('session:two', { x: 0, y: 0, width: 1, height: 1 })
  await new Promise((later) => setTimeout(later, 5))
  const [firstTab] = browser.getState('session:one').tabs
  const [secondTab] = browser.getState('session:two').tabs
  assert.deepEqual(browser.agent.shared('one'), [], 'nothing is shared until the person says so')
  const told = []
  const stop = browser.agent.onUnshared((web) => told.push(web))
  assert.equal(browser.share('session:one', firstTab.id, true).tabs[0].shared, true)
  assert.deepEqual(browser.agent.shared('one'), [views[0].webContents])
  assert.deepEqual(browser.agent.shared('two'), [], 'another conversation does not see it')
  assert.deepEqual(browser.agent.shared('nope'), [])
  // The agent's own tab cannot be "shared": it is the agent's already.
  const own = await browser.agent.createContext()
  await browser.agent.openIn('https://example.test/', own.id)
  const agentTab = browser.getState('session:two').tabs.find((tab) => tab.agent)
  browser.share('session:two', agentTab.id, true)
  assert.equal(browser.getState('session:two').tabs.find((tab) => tab.agent).shared, undefined)
  assert.equal(secondTab.shared, undefined)
  // The person takes it back: the engine is told.
  assert.equal(browser.share('session:one', firstTab.id, false).tabs[0].shared, undefined)
  assert.deepEqual(told, [views[0].webContents])
  assert.deepEqual(browser.agent.shared('one'), [])
  stop()
})
