// Seshat Studio: the Electron window, the Rust host as a sidecar, and the calls the page
// makes of the machine (`src/renderer/native/types.ts` is the list; `electron.ts` is the page's side of each).
import { app, BrowserWindow, dialog, ipcMain, Notification, screen, session, shell, WebContentsView } from 'electron'
import { spawn } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { startHost, hostProgram } from './host.mjs'
import { createBrowser } from './browser.mjs'
import { startCdpRelay } from './cdp-relay.mjs'
import * as files from './files.mjs'
import { copyDataFiles } from './dataFiles.mjs'
import { createTerminals } from './terminal.mjs'
import { createTitleBar } from './titlebar.mjs'
import { fixPath } from './desktop-env.mjs'
import { editionId, productName, repointEngine, seedAnalytics } from './edition.mjs'
import { ensureDefaultSkills, hostApi } from './defaultSkills.mjs'
import { ensureSystemPrograms } from './systemPrograms.mjs'
import { convertToPdf, warmUpPreview } from './pdfPreview.mjs'
import { ensureAnalyticsEnv, findUv } from './analyticsEnv.mjs'

// Before anything starts: a program started from the desktop has a short PATH (what the host and everything it runs inherit).
fixPath()

const here = dirname(fileURLToPath(import.meta.url))
// The edition (phase 32): the general Studio or Seshat Analytics, from the installer's package.json (SESHAT_EDITION in development).
const packageJson = (() => {
  try {
    return JSON.parse(readFileSync(join(here, '..', 'package.json'), 'utf8'))
  } catch {
    return {}
  }
})()
const edition = editionId({ packageJson })
const appName = productName(edition)
const rendererUrl = process.env.ELECTRON_RENDERER_URL
let host = null
let relay = null
let backend = null
let mainWindow = null

// The app's data folder (or the one named), apart from the Tauri app's.
const dataDir = process.env.SESHAT_STUDIO_DATA || join(app.getPath('userData'), 'data')

const toPage = (channel, payload) => mainWindow?.webContents.send(`seshat:${channel}`, payload)
const terminals = createTerminals({ send: toPage })
const titleBar = createTitleBar()

const embedded = createBrowser({ window: () => mainWindow, send: toPage, View: WebContentsView, session })

// The size the window comes back to from maximized (a smaller screen sets the limit), and the smallest it may be: below 960 wide the page
// folds its sidebar and floats its panels over the chat, so a small window stays usable (the sizes of the Tauri window).
const NORMAL_WIDTH = 1500
const NORMAL_HEIGHT = 900
const MIN_WIDTH = 640
const MIN_HEIGHT = 480

function createWindow() {
  const area = screen.getPrimaryDisplay().workAreaSize
  const width = Math.min(NORMAL_WIDTH, area.width)
  const height = Math.min(NORMAL_HEIGHT, area.height)
  mainWindow = new BrowserWindow({
    width,
    height,
    minWidth: Math.min(MIN_WIDTH, width),
    minHeight: Math.min(MIN_HEIGHT, height),
    center: true,
    show: false,
    ...titleBar.options(),
    backgroundColor: '#1e2128',
    title: appName,
    webPreferences: { preload: join(here, 'preload.cjs'), contextIsolation: true, sandbox: true, nodeIntegration: false, spellcheck: false }
  })
  mainWindow.once('ready-to-show', () => {
    mainWindow.maximize()
    mainWindow.show()
  })
  // It starts maximized; restored, it takes its normal size, centred, which the system keeps. Where it is placed from there is left
  // alone: a window put on the left leaves the maximized state too.
  // A link the page opens goes to the person's own browser, never to a window of the app.
  mainWindow.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:/i.test(url)) void shell.openExternal(url)
    return { action: 'deny' }
  })
  if (rendererUrl) void mainWindow.loadURL(rendererUrl)
  else void mainWindow.loadFile(join(here, '..', 'dist', 'index.html'))
  mainWindow.on('closed', () => {
    mainWindow = null
  })
}

/** A call of the page: `seshat:<name>`, answered with what the handler returns (or the error it throws). */
function on(name, handler) {
  ipcMain.handle(`seshat:${name}`, async (_event, payload) => handler(payload ?? {}))
}

function registerCalls() {
  on('backend', () => backend)
  on('app_version', () => app.getVersion())
  on('open_path', ({ path }) => shell.openPath(path))
  on('convert_to_pdf', ({ dataUrl, extension }) => convertToPdf({ dataUrl, extension, cacheDir: join(app.getPath('userData'), 'pdf-preview') }))
  on('show_file', ({ path }) => shell.showItemInFolder(path))
  on('open_external', ({ url }) => shell.openExternal(url))
  on('read_file_data_url', ({ path }) => files.readFileDataUrl(path))
  on('has_project_context_file', ({ projectPath }) => files.hasProjectContextFile(projectPath))
  on('project_path_exists', ({ projectPath }) => files.projectPathExists(projectPath))
  on('open_in_editor', ({ directoryPath }) => {
    return new Promise((done) => {
      const child = spawn('code', [directoryPath], { detached: true, stdio: 'ignore', shell: process.platform === 'win32' })
      child.once('error', () => done(false))
      child.once('spawn', () => {
        child.unref()
        done(true)
      })
    })
  })
  on('fs_list_directory', ({ directoryPath }) => files.listDirectory(directoryPath))
  on('fs_read_text_file', ({ filePath }) => files.readTextFile(filePath))
  on('fs_count_files', ({ directoryPath }) => files.countFiles(directoryPath))
  on('fs_scan_project', ({ directoryPath }) => files.scanProject(directoryPath))
  on('fs_search_files', ({ directoryPath, query }) => files.searchFiles(directoryPath, query))
  on('select_file', async ({ title, defaultPath, filters, properties }) => {
    const chosen = await dialog.showOpenDialog(mainWindow, { title, defaultPath, filters, properties: properties?.length ? properties : ['openFile'] })
    return { canceled: chosen.canceled, filePaths: chosen.filePaths }
  })
  on('copy_data_files', ({ filePaths, directory }) => copyDataFiles(filePaths, directory))
  on('select_directory', async () => {
    const chosen = await dialog.showOpenDialog(mainWindow, { properties: ['openDirectory'] })
    return { canceled: chosen.canceled, filePaths: chosen.filePaths }
  })
  on('save_file', async ({ defaultName, content }) => {
    const chosen = await dialog.showSaveDialog(mainWindow, { defaultPath: defaultName })
    if (chosen.canceled || !chosen.filePath) return { canceled: true }
    await writeFile(chosen.filePath, content, 'utf8')
    return { canceled: false, filePath: chosen.filePath }
  })
  on('notify_show', ({ title, body }) => {
    if (Notification.isSupported()) new Notification({ title, body }).show()
  })
  on('window_minimize', () => mainWindow?.minimize())
  on('window_maximize', () => {
    if (!mainWindow) return
    if (mainWindow.isMaximized()) mainWindow.unmaximize()
    else mainWindow.maximize()
  })
  on('window_close', () => mainWindow?.close())
  on('window_is_maximized', () => mainWindow?.isMaximized() ?? false)
  on('window_title_bar', (look) => titleBar.style(mainWindow, look))
  // The terminal panel's shells.
  on('shell_start', (payload) => terminals.start(payload))
  on('shell_write', (payload) => terminals.write(payload))
  on('shell_resize', (payload) => terminals.resize(payload))
  on('shell_stop', (payload) => terminals.stop(payload))
  on('set_zoom', ({ factor }) => {
    mainWindow?.webContents.setZoomFactor(factor)
    titleBar.zoom(mainWindow, factor)
    embedded.relayout()
  })
  // The browser inside the window.
  on('browser_show', ({ contextId, bounds }) => embedded.show(contextId, bounds))
  on('browser_follow', ({ contextId }) => embedded.follow(contextId))
  on('browser_claim', ({ contextId }) => embedded.claim(contextId))
  on('browser_hide', ({ contextId }) => embedded.hide(contextId))
  on('browser_zoom', ({ contextId, direction }) => embedded.zoom(contextId, direction))
  on('browser_set_bounds', ({ contextId, bounds }) => embedded.setBounds(contextId, bounds))
  on('browser_navigate', ({ contextId, url }) => embedded.navigate(contextId, url))
  on('browser_back', ({ contextId }) => embedded.back(contextId))
  on('browser_forward', ({ contextId }) => embedded.forward(contextId))
  on('browser_reload', ({ contextId }) => embedded.reload(contextId))
  on('browser_get_state', ({ contextId }) => embedded.getState(contextId))
  on('browser_destroy', ({ contextId }) => embedded.destroy(contextId))
  on('browser_new_tab', ({ contextId, url }) => embedded.newTab(contextId, url))
  on('browser_close_tab', ({ contextId, tabId }) => embedded.closeTab(contextId, tabId))
  on('browser_switch_tab', ({ contextId, tabId }) => embedded.switchTab(contextId, tabId))
  on('browser_open_url', ({ url, provider, sessionId }) => embedded.openUrl(url, provider, sessionId))
  on('browser_cover', ({ covered }) => embedded.cover(covered))
  on('browser_set_search', ({ url }) => embedded.setSearch(url))
  on('browser_share_tab', ({ contextId, tabId, shared }) => embedded.share(contextId, tabId, shared))
  on('browser_set_look', ({ track, thumb }) => embedded.setLook({ track, thumb }))
}

// Windows shows a toast only for an app with an id: the installed app's own, and in development the program's path.
app.setAppUserModelId(app.isPackaged ? 'dev.seshat.studio' : process.execPath)

app.whenReady().then(async () => {
  try {
    // The agent's Playwright server drives the browser view's tabs through the relay, at an address that holds a secret of this
    // start: given to the host in its environment, which the agent's commands cannot read. Studio opens no DevTools port.
    relay = await startCdpRelay({
      tabs: embedded.agent,
      version: { chrome: process.versions.chrome, userAgent: app.userAgentFallback, v8: process.versions.v8 }
    })
    // The data-analysis engine and the analyst skill are put in place before the host reads its settings (once; see edition.mjs). Studio has
    // them as the Analytics edition does (phase 33, 33.2c): the analysis of a project runs on them. The demonstration edition keeps `shape`.
    const engineDir = process.env.SESHAT_ANALYTICS_ENGINE || (process.resourcesPath && app.isPackaged ? join(process.resourcesPath, 'analytics-engine') : join(here, '..', '..', '..', 'sidecars', 'analytics-engine'))
    if (existsSync(engineDir)) {
      seedAnalytics({ dataDir, engineDir, privacy: edition === 'analytics' ? 'shape' : 'rows' })
      repointEngine({ dataDir, engineDir })
    }
    host = await startHost({
      dataDir,
      program: hostProgram(process.resourcesPath ? join(process.resourcesPath, 'host') : undefined),
      env: {
        SESHAT_BROWSER_CDP: relay.url,
        // The engine's own endpoint (14.10d), behind the same secret: contexts of its own, its tools' gate and egress.
        SESHAT_BROWSER_ENGINE: relay.engineUrl,
        // The keys go to the system's credential store under the app's own name (the one the Tauri app used, so the keys already there are found); on another data folder (a trial) the service names that
        // folder instead (the host's default), so a trial never touches the real keys.
        ...(process.env.SESHAT_STUDIO_DATA ? {} : { SESHAT_KEYCHAIN_SERVICE: appName })
      }
    })
    backend = { origin: host.origin, token: host.token }
    // The skills everyone needs (decks, documents) come by themselves, in the background; a failure waits for the next start.
    // Seshat Analytics: the engine's Python environment is made in the background at the first start (uv, shipped with the app), then the
    // host starts the engine by reloading its servers. A development run on a named Python (SESHAT_ANALYTICS_PYTHON) makes nothing.
    if (existsSync(engineDir) && !process.env.SESHAT_ANALYTICS_PYTHON) {
      const api = hostApi(backend)
      void ensureAnalyticsEnv({ dataDir, engineDir, uv: findUv({ resourcesPath: process.resourcesPath }), log: (line) => console.log(line) }).then(async (result) => {
        console.log(`analysis engine environment: ${result}`)
        if (result === 'made') await api.post('/mcp/reload', {}).catch(() => undefined)
        // No uv at all is a development run without it: nothing to tell the person.
        if (result.startsWith('failed') && result !== 'failed:no-uv' && Notification.isSupported()) {
          new Notification({ title: appName, body: 'The analysis engine could not be prepared. Check the internet connection and restart the app.' }).show()
        }
      })
    }
    if (!process.env.SESHAT_NO_DEFAULT_SKILLS) {
      // The programs of the system the skills need (LibreOffice, Node.js) first: they are what the skills' scripts run on.
      void ensureSystemPrograms({ log: (line) => console.log(line) }).then(() => ensureDefaultSkills({ api: hostApi(backend), log: (line) => console.log(line) }))
    }
    // LibreOffice builds its profile on first use (about ten seconds): do it now, in the background, so the first report preview is quick.
    // After the programs step when that one runs, so a LibreOffice just installed is found.
    void (process.env.SESHAT_NO_DEFAULT_SKILLS ? Promise.resolve() : ensureSystemPrograms({ log: () => {} }))
      .then(() => warmUpPreview({ cacheDir: join(app.getPath('userData'), 'pdf-preview') }))
      .then((warm) => console.log(`preview warm-up: ${warm ? 'ready' : 'skipped'}`))
  } catch (error) {
    dialog.showErrorBox(appName, String(error?.message ?? error))
    app.quit()
    return
  }
  registerCalls()
  createWindow()
})

app.on('window-all-closed', () => app.quit())
// The app quits once its host has ended: told to stop, the host closes its browsers and ends its servers, which write down what they hold. An
// app that quits at once takes the host with it before it has done so (23.8k).
let hostEnding = false
app.on('before-quit', (event) => {
  // Every shell of the terminal panel ends with the window.
  terminals.stopAll()
  if (!host) {
    // The browser's server drives the view through the relay until the host has ended it.
    relay?.close()
    return
  }
  event.preventDefault()
  if (hostEnding) return
  hostEnding = true
  mainWindow?.hide()
  void host.stop().then(() => {
    host = null
    app.quit()
  })
})
