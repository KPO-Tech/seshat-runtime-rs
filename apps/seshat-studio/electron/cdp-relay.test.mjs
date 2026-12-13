// The relay with tabs that stand for Electron's: what it answers, what it passes to a tab and what it refuses.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { EventEmitter, once } from 'node:events'
import { WebSocket } from 'ws'
import { reachable, refusal, startCdpRelay } from './cdp-relay.mjs'

/** A tab whose debugger records what it is asked. */
function fakeTab(targetId) {
  const contents = new EventEmitter()
  const debug = new EventEmitter()
  let held = false
  contents.asked = []
  contents.isDestroyed = () => false
  contents.debugger = Object.assign(debug, {
    attach: () => (held = true),
    detach: () => (held = false),
    isAttached: () => held,
    sendCommand: async (method, params, sessionId) => {
      if (method === 'Target.getTargetInfo') return { targetInfo: { targetId, type: 'page', url: 'https://example.test/' } }
      contents.asked.push([method, params, sessionId])
      return { done: method }
    }
  })
  return contents
}

function fakeTabs() {
  const open = [fakeTab('tab-one')]
  const listeners = new Set()
  return {
    all: open,
    closed: [],
    list: () => [...open],
    onTab: (listener) => (listeners.add(listener), () => listeners.delete(listener)),
    async open(url) {
      const tab = fakeTab(`tab-${open.length + 1}`)
      tab.url = url
      open.push(tab)
      for (const listener of listeners) listener(tab)
      return tab
    },
    close(tab) {
      this.closed.push(tab)
    },
    // The engine's side (14.10d): contexts of its own, tabs opened in them, downloads routed per context.
    contexts: new Map(),
    disposed: [],
    downloadSettings: [],
    sharedTabs: [],
    unshared: new Set(),
    shared(conversation) {
      return this.sharedTabs.filter((tab) => tab.conversation === conversation)
    },
    onUnshared(listener) {
      this.unshared.add(listener)
      return () => this.unshared.delete(listener)
    },
    createContext(options = {}) {
      const id = `ctx-${this.contexts.size + 1}`
      this.contexts.set(id, [])
      this.made = [...(this.made ?? []), options]
      return { id }
    },
    async openIn(url, contextId) {
      const tab = fakeTab(`tab-${open.length + 1}`)
      tab.url = url
      tab.contextId = contextId
      open.push(tab)
      this.contexts.get(contextId).push(tab)
      return tab
    },
    disposeContext(id) {
      this.disposed.push(id)
      this.contexts.delete(id)
    },
    downloads(id, settings, notify) {
      this.downloadSettings.push([id, settings.behavior, settings.downloadPath])
      this.notify = notify
    }
  }
}

const version = { chrome: '1.2.3', userAgent: 'test', v8: '4' }

async function client(url, options, engineUrl) {
  const found = engineUrl ? { webSocketDebuggerUrl: engineUrl } : await (await fetch(`${url}/json/version/`)).json()
  const socket = new WebSocket(found.webSocketDebuggerUrl, options)
  await once(socket, 'open')
  const events = []
  const waiting = new Map()
  let id = 0
  socket.on('message', (data) => {
    const message = JSON.parse(data.toString())
    if (message.id === undefined) events.push(message)
    else waiting.get(message.id)?.(message)
  })
  const call = (method, params, sessionId) =>
    new Promise((done) => {
      id += 1
      waiting.set(id, done)
      socket.send(JSON.stringify({ id, method, params, sessionId }))
    })
  return { socket, call, events }
}

test('only the address with its secret answers, and never a web page', async (t) => {
  const relay = await startCdpRelay({ tabs: fakeTabs(), version })
  t.after(() => relay.close())
  const origin = new URL(relay.url).origin
  const secret = new URL(relay.url).pathname
  assert.match(secret, /^\/[0-9a-f]{48}$/)
  for (const path of ['/json/version', '/json', '/json/list', `${secret}x/json/version`, `${secret}/json/list`]) {
    assert.equal((await fetch(origin + path)).status, 404, path)
  }
  assert.equal((await fetch(`${relay.url}/json/version`)).status, 200)
  assert.equal((await fetch(`${relay.url}/json/version`, { headers: { Origin: 'http://example.test' } })).status, 404)
  const socket = `ws://${new URL(relay.url).host}`
  for (const [path, options] of [['/devtools', {}], [`${secret}/devtools`, { origin: 'http://example.test' }]]) {
    const refused = new WebSocket(socket + path, options)
    await once(refused, 'error')
  }
  const other = await startCdpRelay({ tabs: fakeTabs(), version })
  t.after(() => other.close())
  assert.notEqual(new URL(other.url).pathname, secret)
})

test('a client is told of the tabs, drives one, and opens and closes tabs', async (t) => {
  const tabs = fakeTabs()
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call, events } = await client(relay.url)
  assert.equal((await call('Browser.getVersion')).result.product, 'Chrome/1.2.3')
  await call('Target.setAutoAttach', { autoAttach: true, flatten: true })
  assert.deepEqual(events.map((one) => [one.method, one.params.targetInfo.targetId]), [['Target.attachedToTarget', 'tab-one']])
  const session = events[0].params.sessionId
  assert.deepEqual((await call('Runtime.evaluate', { expression: '1' }, session)).result, { done: 'Runtime.evaluate' })
  // A frame of the tab has a session of its own, passed with its id.
  tabs.all[0].debugger.emit('message', {}, 'Target.attachedToTarget', { sessionId: 'frame' }, '')
  await call('DOM.getDocument', {}, 'frame')
  assert.deepEqual(tabs.all[0].asked.at(-1), ['DOM.getDocument', {}, 'frame'])
  assert.match((await call('Runtime.evaluate', {}, 'another')).error.message, /Session with given id not found/)

  const made = await call('Target.createTarget', { url: 'https://example.test/new' })
  assert.equal(made.result.targetId, 'tab-2')
  assert.equal(events.filter((one) => one.params.targetInfo?.targetId === 'tab-2').length, 1, 'told once')
  await call('Target.closeTarget', { targetId: 'tab-2' })
  assert.deepEqual(tabs.closed, [tabs.all[1]])
  for (const url of ['file:///etc/passwd', 'devtools://devtools', 'chrome://version']) {
    assert.match((await call('Target.createTarget', { url })).error.message, /not an address/)
  }

  // A client that leaves gives the debuggers back.
  socket.close()
  await once(socket, 'close')
  await new Promise((later) => setTimeout(later, 50))
  assert.equal(tabs.all[0].debugger.isAttached(), false)
  assert.equal(tabs.all[0].debugger.listenerCount('message'), 0)
})

test('a tab is raised before each call passed to it, and for no call of the browser', async (t) => {
  const tabs = fakeTabs()
  const [tab] = tabs.all
  const order = []
  tabs.raise = (contents) => order.push(contents === tab ? 'raised' : 'another')
  const send = tab.debugger.sendCommand
  tab.debugger.sendCommand = async (method, ...rest) => {
    if (method !== 'Target.getTargetInfo') order.push(method)
    return send(method, ...rest)
  }
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call, events } = await client(relay.url)
  t.after(() => socket.close())
  await call('Target.setAutoAttach', { autoAttach: true })
  await call('Browser.getVersion')
  const session = events[0].params.sessionId
  await call('Input.dispatchMouseEvent', { type: 'mouseMoved' }, session)
  await call('Runtime.evaluate', {}, session)
  assert.deepEqual(order, ['raised', 'Input.dispatchMouseEvent', 'raised', 'Runtime.evaluate'])
  // A refused call raises nothing.
  await call('Target.getTargets', {}, session)
  assert.equal(order.length, 4)
})

test('the calls that act on a tab are told of, and those every tab is asked are not', async (t) => {
  const tabs = fakeTabs()
  const [tab] = tabs.all
  const acted = []
  let current
  tabs.acted = (contents) => acted.push(contents === tab ? current : 'another tab')
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call, events } = await client(relay.url)
  t.after(() => socket.close())
  await call('Target.setAutoAttach', { autoAttach: true })
  const session = events[0].params.sessionId
  for (const method of ['Runtime.callFunctionOn', 'Runtime.evaluate', 'Page.enable', 'Page.getFrameTree', 'Page.getLayoutMetrics',
    'DOM.describeNode', 'Network.enable', 'Page.navigate', 'Page.navigateToHistoryEntry', 'Page.reload', 'Page.bringToFront',
    'Page.captureScreenshot', 'Input.dispatchMouseEvent', 'Input.dispatchKeyEvent', 'Input.insertText']) {
    current = method
    await call(method, method === 'Page.navigate' ? { url: 'https://example.test' } : {}, session)
  }
  assert.deepEqual(acted, ['Page.navigate', 'Page.navigateToHistoryEntry', 'Page.reload', 'Page.bringToFront', 'Page.captureScreenshot',
    'Input.dispatchMouseEvent', 'Input.dispatchKeyEvent', 'Input.insertText'])
})

test('a tab is made to draw while its picture is taken, and no longer', async (t) => {
  const tabs = fakeTabs()
  const [tab] = tabs.all
  let asked = 0
  tab.capturePage = async () => {
    asked += 1
  }
  const send = tab.debugger.sendCommand
  tab.debugger.sendCommand = async (method, ...rest) => {
    if (method !== 'Page.captureScreenshot') return send(method, ...rest)
    await new Promise((later) => setTimeout(later, 350))
    return { data: 'picture' }
  }
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call, events } = await client(relay.url)
  t.after(() => socket.close())
  await call('Target.setAutoAttach', { autoAttach: true })
  const session = events[0].params.sessionId
  await call('Runtime.evaluate', {}, session)
  assert.equal(asked, 0, 'only a picture asks')
  assert.deepEqual((await call('Page.captureScreenshot', { format: 'png' }, session)).result, { data: 'picture' })
  const during = asked
  assert.ok(during >= 3, `asked again until the picture is there: ${during}`)
  await new Promise((later) => setTimeout(later, 300))
  assert.equal(asked, during, 'not after')
})

test('nothing of the app but the tabs can be named', async (t) => {
  const tabs = fakeTabs()
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call, events } = await client(relay.url)
  t.after(() => socket.close())
  await call('Target.setAutoAttach', { autoAttach: true })
  const session = events[0].params.sessionId
  const window = { targetId: 'studio-window' }
  for (const [method, params, inSession] of [
    ['Target.getTargets', {}],
    ['Target.attachToTarget', window],
    ['Target.getTargetInfo', window],
    ['Target.getTargets', {}, session],
    ['Target.attachToTarget', window, session],
    ['Target.getTargetInfo', window, session],
    ['Target.attachToBrowserTarget', {}, session],
    ['Target.exposeDevToolsProtocol', window, session],
    ['Target.createTarget', { url: 'https://example.test' }, session],
    ['Target.detachFromTarget', { sessionId: 'not-ours' }, session],
    ['Browser.close', {}, session],
    ['Tethering.bind', { port: 9 }, session],
    ['SystemInfo.getProcessInfo', {}, session],
    ['Page.navigate', { url: 'file:///etc/passwd' }, session],
    ['Page.navigate', { url: 'FILE:///etc/passwd' }, session],
    ['Page.navigate', { url: ' file:///etc/passwd' }, session],
    ['Fetch.continueRequest', { requestId: '1', url: 'file:///etc/passwd' }, session],
    ['DOM.setFileInputFiles', { files: ['/etc/passwd'] }, session],
    ['Input.dispatchDragEvent', { data: { files: ['/etc/passwd'] } }, session],
    ['Page.setDownloadBehavior', { behavior: 'allow', downloadPath: '/' }, session],
    ['Network.loadNetworkResource', { url: 'file:///etc/passwd' }, session]
  ]) {
    const answer = await call(method, params, inSession)
    assert.ok(answer.error, `${method} ${JSON.stringify(params)} was answered: ${JSON.stringify(answer.result)}`)
  }
  assert.deepEqual(tabs.all[0].asked, [], 'none reached a tab')
})

test('what stays inside a tab is passed on', () => {
  const tab = { targetId: 'mine', owns: (id) => id === 'frame' }
  for (const [method, params] of [
    ['Target.setAutoAttach', {}],
    ['Target.getTargetInfo', {}],
    ['Target.getTargetInfo', { targetId: 'mine' }],
    ['Target.detachFromTarget', { sessionId: 'frame' }],
    ['Page.navigate', { url: 'https://example.test' }],
    ['Page.captureScreenshot', {}],
    ['Fetch.continueRequest', { requestId: '1' }],
    ['Input.dispatchDragEvent', { data: { items: [] } }],
    ['Input.dispatchMouseEvent', {}]
  ]) {
    assert.equal(refusal(method, params, tab), null, method)
  }
  assert.equal(reachable('about:blank'), true)
  assert.equal(reachable('data:text/html,x'), true)
  for (const url of ['file:///c:/x', 'about:config', 'javascript:alert(1)', 'view-source:file:///x', undefined]) assert.equal(reachable(url), false, String(url))
})

test('the engine has contexts of its own, opens tabs in them, and is given those tabs and no other', async (t) => {
  const tabs = fakeTabs()
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  assert.match(relay.engineUrl, /^ws:\/\/127\.0\.0\.1:\d+\/[0-9a-f]{48}\/engine$/)
  const { socket, call, events } = await client(relay.url, undefined, relay.engineUrl)
  t.after(() => socket.close())

  // Nothing of the person's is announced, even when it is asked for.
  assert.deepEqual((await call('Target.setAutoAttach', { autoAttach: true, flatten: true })).result, {})
  assert.deepEqual(events, [])
  assert.match((await call('Target.createTarget', { url: 'https://example.test/' })).error.message, /context of its own/)

  const context = (await call('Target.createBrowserContext', { disposeOnDetach: true })).result.browserContextId
  const made = (await call('Target.createTarget', { url: 'https://example.test/a', browserContextId: context })).result
  assert.equal(tabs.contexts.get(context).length, 1)
  const attached = (await call('Target.attachToTarget', { targetId: made.targetId, flatten: true })).result.sessionId
  assert.equal(events.find((one) => one.method === 'Target.attachedToTarget').params.sessionId, attached)
  assert.deepEqual((await call('Runtime.evaluate', { expression: '1' }, attached)).result, { done: 'Runtime.evaluate' })
  // The person's own tab cannot be reached by its target id.
  assert.match((await call('Target.attachToTarget', { targetId: 'tab-one', flatten: true })).error.message, /No target/)

  // The engine's tools ask the person and keep a path inside the working directory before this: its profile may hand a file.
  assert.deepEqual((await call('DOM.setFileInputFiles', { files: ['x'], nodeId: 1 }, attached)).result, { done: 'DOM.setFileInputFiles' })
  // What stays refused for every profile: an address that is not the web, and a tab other than its own.
  assert.match((await call('Page.navigate', { url: 'file:///etc/passwd' }, attached)).error.message, /not an address/)
  assert.match((await call('Target.attachToTarget', { targetId: 'x', sessionId: attached }, attached)).error.message, /not for the agent/)

  // Downloads are routed per context, and the context's events reach the client.
  await call('Browser.setDownloadBehavior', { behavior: 'allowAndName', downloadPath: 'C:/dl', browserContextId: context, eventsEnabled: true })
  assert.deepEqual(tabs.downloadSettings, [[context, 'allowAndName', 'C:/dl']])
  tabs.notify('Browser.downloadWillBegin', { guid: 'g', url: 'https://example.test/f', suggestedFilename: 'f.csv' })
  await new Promise((later) => setTimeout(later, 30))
  assert.equal(events.at(-1).method, 'Browser.downloadWillBegin')
  assert.match((await call('Browser.setDownloadBehavior', { behavior: 'deny', browserContextId: 'nope' })).error.message, /No context/)

  // Disposing a context gives its tabs back; a client that leaves disposes the rest.
  await call('Target.disposeBrowserContext', { browserContextId: context })
  assert.deepEqual(tabs.disposed, [context])
  const second = (await call('Target.createBrowserContext', {})).result.browserContextId
  socket.close()
  await once(socket, 'close')
  await new Promise((later) => setTimeout(later, 50))
  assert.deepEqual(tabs.disposed, [context, second])
})

test('the endpoints are told apart: the engine endpoint is not Playwright one, and neither opens to a web page', async (t) => {
  const relay = await startCdpRelay({ tabs: fakeTabs(), version })
  t.after(() => relay.close())
  const playwright = await client(relay.url)
  t.after(() => playwright.socket.close())
  // Playwright's profile keeps its refusals: no context of its own, no file.
  assert.match((await playwright.call('Target.createBrowserContext', {})).error.message, /not for the agent/)
  assert.match((await playwright.call('Target.attachToTarget', { targetId: 'tab-one' })).error.message, /not for the agent/)
  const refused = new WebSocket(relay.engineUrl, { origin: 'http://example.test' })
  await once(refused, 'error')
})

test("the engine may ask for the person's own session, and says so to the app", async (t) => {
  const tabs = fakeTabs()
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call } = await client(relay.url, undefined, relay.engineUrl)
  t.after(() => socket.close())
  await call('Target.createBrowserContext', { disposeOnDetach: true })
  await call('Target.createBrowserContext', { disposeOnDetach: true, seshatSession: 'person' })
  assert.deepEqual(tabs.made, [{ person: false }, { person: true }])
  // Playwright's endpoint cannot ask for either.
  const playwright = await client(relay.url)
  t.after(() => playwright.socket.close())
  assert.match((await playwright.call('Target.createBrowserContext', { seshatSession: 'person' })).error.message, /not for the agent/)
})

test("the engine is told of the tabs the person shared with its conversation, acts in them, and is never allowed to dress them", async (t) => {
  const tabs = fakeTabs()
  const shared = tabs.all[0]
  shared.conversation = 'conv-1'
  shared.getTitle = () => 'Their page'
  shared.getURL = () => 'https://example.test/theirs'
  const other = fakeTab('tab-other')
  other.conversation = 'conv-2'
  tabs.all.push(other)
  tabs.sharedTabs.push(shared, other)
  const relay = await startCdpRelay({ tabs, version })
  t.after(() => relay.close())
  const { socket, call, events } = await client(relay.url, undefined, relay.engineUrl)
  t.after(() => socket.close())

  // Nothing is offered without a conversation, and the other conversation's share is not seen.
  assert.deepEqual((await call('Target.getTargets', {})).result.targetInfos, [])
  const listed = (await call('Target.getTargets', { seshatConversation: 'conv-1' })).result.targetInfos
  assert.deepEqual(listed.map((info) => [info.targetId, info.title, info.url]), [['tab-one', 'Their page', 'https://example.test/theirs']])
  assert.match((await call('Target.attachToTarget', { targetId: 'tab-other', flatten: true })).error.message, /No target/)
  const session = (await call('Target.attachToTarget', { targetId: 'tab-one', flatten: true })).result.sessionId
  assert.deepEqual((await call('Runtime.evaluate', { expression: '1' }, session)).result, { done: 'Runtime.evaluate' })
  assert.deepEqual((await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 }, session)).result, { done: 'Input.dispatchMouseEvent' })
  // The person's tab keeps its size, its agent string, its scripts and its own network.
  for (const method of ['Emulation.setDeviceMetricsOverride', 'Emulation.setUserAgentOverride', 'Fetch.enable', 'Page.addScriptToEvaluateOnNewDocument']) {
    assert.match((await call(method, {}, session)).error.message, /not for the agent/, method)
  }
  // A tab of the engine's own context is not under that rule.
  const context = (await call('Target.createBrowserContext', {})).result.browserContextId
  const made = (await call('Target.createTarget', { url: 'https://example.test/', browserContextId: context })).result.targetId
  const ownSession = (await call('Target.attachToTarget', { targetId: made, flatten: true })).result.sessionId
  assert.deepEqual((await call('Emulation.setDeviceMetricsOverride', {}, ownSession)).result, { done: 'Emulation.setDeviceMetricsOverride' })

  // The person takes the share back: the debugger goes, and the engine is told its session is gone.
  events.length = 0
  for (const listener of tabs.unshared) listener(shared)
  await new Promise((later) => setTimeout(later, 50))
  assert.equal(shared.debugger.isAttached(), false)
  assert.equal(events.find((one) => one.method === 'Target.detachedFromTarget').params.sessionId, session)
  assert.match((await call('Runtime.evaluate', { expression: '1' }, session)).error.message, /Session with given id not found/)
})
