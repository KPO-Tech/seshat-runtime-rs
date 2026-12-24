// What the Electron shell of Seshat Studio gives the page. Each member is one call into the shell (a handler of `electron/main.mjs`),
// so what the page may ask of the machine is listed here and nowhere else.
import type { BrowserPanelState, Native, OpenDialogOptions, ShellDataEvent, ShellExitEvent } from './types'

/** The bridge the preload script puts on `window` (see `electron/preload.cjs`). */
export type Bridge = {
  invoke: <T = unknown>(channel: string, payload?: unknown) => Promise<T>
  on: <T = unknown>(channel: string, listener: (payload: T) => void) => () => void
}

declare global {
  interface Window {
    seshatElectron?: Bridge
  }
}

export function electronNative(bridge: Bridge): Native {
  const call = bridge.invoke
  return {
    backend: () => call('backend'),
    getVersion: () => call('app_version'),
    openPath: async (path) => {
      await call('open_path', { path })
    },
    openLocalPath: async (path) => {
      await call('open_path', { path })
    },
    convertToPdf: (dataUrl, extension) => call('convert_to_pdf', { dataUrl, extension }),
    showFile: (path) => call('show_file', { path }),
    openExternal: (url) => call('open_external', { url }),
    readFileDataURL: (path) => call('read_file_data_url', { path }),
    hasProjectContextFile: (projectPath) => call('has_project_context_file', { projectPath }),
    projectPathExists: (projectPath) => call('project_path_exists', { projectPath }),
    openInEditor: (directoryPath) => call('open_in_editor', { directoryPath }),
    fs: {
      listDirectory: (directoryPath) => call('fs_list_directory', { directoryPath }),
      readTextFile: (filePath) => call('fs_read_text_file', { filePath }),
      countFiles: (directoryPath) => call('fs_count_files', { directoryPath }),
      scanProject: (directoryPath) => call('fs_scan_project', { directoryPath }),
      searchFiles: (directoryPath, query) => call('fs_search_files', { directoryPath, query }),
      readImage: (filePath) => call('read_file_data_url', { path: filePath })
    },
    selectFile: (options?: OpenDialogOptions) => call('select_file', options ?? {}),
    copyDataFiles: (filePaths, directory) => call('copy_data_files', { filePaths, directory }),
    saveFile: (defaultName, content) => call('save_file', { defaultName, content }),
    dialog: { openDirectory: () => call('select_directory') },
    notify: { show: ({ title, body }) => call('notify_show', { title, body }) },
    appearance: {
      setZoom: (factor) => {
        void call('set_zoom', { factor })
      }
    },
    browser: {
      show: (contextId, bounds) => call('browser_show', { contextId, bounds }),
      hide: (contextId) => call('browser_hide', { contextId }),
      follow: (contextId) => call('browser_follow', { contextId }),
      claim: (contextId) => call('browser_claim', { contextId }),
      openUrl: (url, provider, sessionId) => call('browser_open_url', { url, provider, sessionId }),
      navigate: (contextId, url) => call('browser_navigate', { contextId, url }),
      back: (contextId) => call('browser_back', { contextId }),
      forward: (contextId) => call('browser_forward', { contextId }),
      reload: (contextId) => call('browser_reload', { contextId }),
      setBounds: (contextId, bounds) => call('browser_set_bounds', { contextId, bounds }),
      zoom: (contextId, direction) => call('browser_zoom', { contextId, direction }),
      setSearch: (url) => call('browser_set_search', { url }),
      shareTab: (contextId, tabId, shared) => call('browser_share_tab', { contextId, tabId, shared }),
      setLook: (look) => call('browser_set_look', look),
      getState: (contextId) => call('browser_get_state', { contextId }),
      destroy: (contextId) => call('browser_destroy', { contextId }),
      newTab: (contextId, url) => call('browser_new_tab', { contextId, url }),
      closeTab: (contextId, tabId) => call('browser_close_tab', { contextId, tabId }),
      switchTab: (contextId, tabId) => call('browser_switch_tab', { contextId, tabId }),
      onStateChange: (contextId, listener) => bridge.on<{ contextId: string; state: BrowserPanelState }>('browser-state', (event) => event.contextId === contextId && listener(event.state)),
      onPanelOpened: () => () => undefined,
      onPanelClosed: () => () => undefined
    },
    shell: {
      start: (payload) => call('shell_start', payload),
      write: (id, data) => call('shell_write', { id, data }),
      resize: (id, cols, rows) => call('shell_resize', { id, cols, rows }),
      stop: (id) => call('shell_stop', { id }),
      onData: (id, listener) => bridge.on<ShellDataEvent>('shell-data', (event) => event.id === id && listener(event)),
      onExit: (id, listener) => bridge.on<ShellExitEvent>('shell-exit', (event) => event.id === id && listener(event))
    },
    window: {
      minimize: () => call('window_minimize'),
      maximize: () => call('window_maximize'),
      close: () => call('window_close'),
      isMaximized: () => call('window_is_maximized'),
      setTitleBar: (look) => call('window_title_bar', look)
    }
  }
}
