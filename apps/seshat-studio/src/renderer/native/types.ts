/**
 * What the desktop shell gives the page, beyond what the web has. The members that are not optional are in every shell;
 * the optional ones are capabilities a shell may add (an embedded browser, a terminal, local models, updates...): the page
 * shows the feature only when the member is there. Seshat Studio's shell is Tauri; see `native/tauri.ts`.
 */
export type Native = {
    /** Where the in-process host listens and the token its routes need (the shell starts it). */
    backend: () => Promise<Backend>
    getVersion: () => Promise<string>
    openPath: (p: string) => Promise<void>
    openLocalPath: (p: string) => Promise<void>
    /** A PDF of a Word or PowerPoint file given as a data URL, made by LibreOffice when the machine has it (the Electron shell only). */
    convertToPdf?: (dataUrl: string, extension: string) => Promise<{ ok: true; dataUrl: string } | { ok: false; reason: 'no-libreoffice' | 'unsupported' | 'too-large' | 'failed' }>
    openTerminal?: (p: string) => Promise<void>
    showFile: (p: string) => Promise<void>
    readFileDataURL: (p: string) => Promise<string>
    hasProjectContextFile: (projectPath: string) => Promise<boolean>
    projectPathExists: (projectPath: string) => Promise<boolean>
    openInEditor?: (directoryPath: string) => Promise<boolean>
    fs: {
      listDirectory: (directoryPath: string) => Promise<Array<{ name: string; isDirectory: boolean }>>
      readTextFile: (filePath: string) => Promise<string>
      countFiles: (directoryPath: string) => Promise<{ count: number; capped: boolean }>
      scanProject: (directoryPath: string) => Promise<{ count: number; capped: boolean; bytes: number; recent: Array<{ path: string; name: string; modifiedMs: number }>; createdMs: number }>
      searchFiles: (directoryPath: string, query: string) => Promise<Array<{ path: string; relativePath: string; name: string; isDirectory: boolean }>>
      readImage: (filePath: string) => Promise<string>
    }
    openExternal: (url: string) => Promise<void>
    openMail?: (draft: { to?: string; subject?: string; body?: string }) => Promise<void>
    setLanguage?: (code: string) => Promise<void>
    selectFile: (opts?: OpenDialogOptions) => Promise<OpenDialogResult>
    /** Copies data files into a project's folder (never over one that is there): what was copied and what was left out. */
    copyDataFiles?: (filePaths: string[], directory: string) => Promise<{ copied: string[]; skipped: Array<{ name: string; reason: 'type' | 'failed' }> }>
    saveFile: (defaultName: string, content: string) => Promise<{ canceled: boolean; filePath?: string }>
    dialog: {
      openDirectory: () => Promise<OpenDialogResult>
    }
    window: {
      minimize: () => Promise<void>
      maximize: () => Promise<void>
      close: () => Promise<void>
      isMaximized: () => Promise<boolean>
      /** What the system's buttons look like over the page's title bar (they are drawn on Windows only). */
      setTitleBar?: (look: { color: string; symbolColor: string; height: number }) => Promise<void>
    }
    secureStore?: {
      set: (key: string, value: string) => Promise<void>
      get: (key: string) => Promise<string | null>
      delete: (key: string) => Promise<void>
    }
    setup?: {
      state: () => Promise<{ completed: boolean }>
      plan: () => Promise<SetupPlan>
      run: (selection: SetupSelection) => Promise<void>
      complete: () => Promise<void>
      onProgress: (listener: (progress: SetupProgress) => void) => () => void
    }
    whisper?: {
      status: () => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      models: () => Promise<Array<{ id: string; filename: string; label: string; approxSizeBytes: number; description: string }>>
      downloadDefaults: () => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      downloadModel: (modelId: string) => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      activateModel: (modelId: string) => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      deleteModel: (modelId: string) => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      enable: () => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      disable: () => Promise<{ supported: boolean; running: boolean; port?: number; activeModelId: string; downloadedModelIds: string[] }>
      getSettings: () => Promise<{ threads: number | null; automaticThreads: number; cores: number }>
      setSettings: (settings: { threads: number | null }) => Promise<{ threads: number | null; automaticThreads: number; cores: number }>
      onProgress: (listener: (progress: { phase: 'binary' | 'model'; modelId?: string; receivedBytes: number; totalBytes: number }) => void) => () => void
    }
    llama?: {
      status: () => Promise<LlamaStatus>
      provision: () => Promise<LlamaStatus>
      downloadModel: (modelId: string) => Promise<LlamaStatus>
      addCustomModel: (repo: string, filename: string) => Promise<LlamaStatus>
      activateModel: (modelId: string) => Promise<LlamaStatus>
      deleteModel: (modelId: string) => Promise<LlamaStatus>
      enable: () => Promise<LlamaStatus>
      disable: () => Promise<LlamaStatus>
      onProgress: (listener: (progress: { phase: 'binary' | 'model'; modelId?: string; receivedBytes: number; totalBytes: number }) => void) => () => void
    }
    appearance?: {
      setZoom: (factor: number) => void
    }
    envVars?: {
      catalog: () => Promise<Array<{ key: string; label: string; description: string; group: string; groupLabel: string; helpUrl?: string; hidden?: boolean }>>
      status: () => Promise<Record<string, boolean>>
      set: (key: string, value: string) => Promise<void>
      delete: (key: string) => Promise<void>
      restartBackend: () => Promise<{ ok: boolean; error?: string }>
    }
    browser?: {
      show: (contextId: string, bounds?: { x: number; y: number; width: number; height: number }) => Promise<BrowserPanelState>
      hide: (contextId: string) => Promise<BrowserPanelState>
      /** The conversation on screen, its panel open or not: a tab the agent opens goes to it. */
      follow: (contextId: string) => Promise<void>
      /** The conversation on screen that is browsing, whose the agent's tab becomes; `null` when none is. */
      claim: (contextId: string | null) => Promise<void>
      openUrl: (url: string, provider?: string, sessionId?: string) => Promise<{ provider: string; browser_url: string; target_id: string; tab_id: string; url: string }>
      navigate: (contextId: string, url: string) => Promise<BrowserPanelState>
      back: (contextId: string) => Promise<BrowserPanelState>
      forward: (contextId: string) => Promise<BrowserPanelState>
      reload: (contextId: string) => Promise<BrowserPanelState>
      setBounds: (contextId: string, bounds: { x: number; y: number; width: number; height: number }) => Promise<BrowserPanelState>
      /** Zooms the active page of a context (the browser's own zoom, which the person controls). */
      zoom?: (contextId: string, direction: 'in' | 'out' | 'reset') => Promise<BrowserPanelState>
      /** The engine a lone word typed in the address bar or in a new tab is looked up with: the address its query goes to. */
      setSearch?: (url: string) => Promise<void>
      /** The person shares one of their tabs with the agent, or takes it back: the agent may then read and act in it. */
      shareTab?: (contextId: string, tabId: string, shared: boolean) => Promise<BrowserPanelState>
      /** The colours of the app's theme, for the thin scrollbars the pages of the browser are given. */
      setLook?: (look: { track: string; thumb: string }) => Promise<void>
      getState: (contextId: string) => Promise<BrowserPanelState>
      destroy: (contextId: string) => Promise<BrowserPanelState>
      newTab: (contextId: string, url?: string) => Promise<BrowserPanelState>
      closeTab: (contextId: string, tabId: string) => Promise<BrowserPanelState>
      switchTab: (contextId: string, tabId: string) => Promise<BrowserPanelState>
      onStateChange: (contextId: string, listener: (state: BrowserPanelState) => void) => () => void
      onPanelOpened: (contextId: string, listener: (state: BrowserPanelState) => void) => () => void
      onPanelClosed: (contextId: string, listener: (state: BrowserPanelState) => void) => () => void
    }
    shell?: {
      start: (payload: { id: string; cwd: string; cols: number; rows: number }) => Promise<{ id: string; shell: string; cwd: string; pid?: number }>
      write: (id: string, data: string) => Promise<void>
      resize: (id: string, cols: number, rows: number) => Promise<void>
      stop: (id: string) => Promise<void>
      onData: (id: string, listener: (event: ShellDataEvent) => void) => () => void
      onExit: (id: string, listener: (event: ShellExitEvent) => void) => () => void
    }
    background?: {
      setBusy: (count: number) => Promise<void>
    }
    backendStatus?: {
      onChange: (listener: (status: { state: 'restarting' | 'ready' | 'failed'; detail?: string }) => void) => () => void
    }
    notify?: {
      show: (notice: { title: string; body?: string; route?: string }) => Promise<void>
      /** A click on a notification, with the page it names (absent where clicks do not reach the app yet). */
      onOpen?: (listener: (route: string) => void) => () => void
    }
    updates?: {
      checkNow: () => Promise<{ ok: boolean; error?: string }>
      quitAndInstall: () => Promise<void>
      ready: () => Promise<{ version: string } | null>
      onAvailable: (listener: (payload: { version: string }) => void) => () => void
      onNotAvailable: (listener: () => void) => () => void
      onDownloaded: (listener: (payload: { version: string }) => void) => () => void
      onError: (listener: (payload: { message: string }) => void) => () => void
    }
}

export type BrowserPanelState = {
  activeTabId: string | null
  tabs: Array<{
    id: string
    label: string
    url: string
    status: 'loading' | 'ready'
    canGoBack: boolean
    canGoForward: boolean
    /** The page zoom, 1 for 100 %. */
    zoom?: number
    /** Whose it is when it is the agent's: its own session, or the person's signed-in one that they lent. */
    agent?: 'private' | 'signed_in'
    /** The person shared it with the agent. */
    shared?: boolean
  }>
}

export type SetupComponentId = 'title' | 'speech' | 'ocr'
export type SetupOption = { id: string; label: string; sizeBytes: number; description: string; recommended: boolean; installed?: boolean; active?: boolean }
export type SetupPlan = {
  components: Array<{ id: SetupComponentId; available: boolean; unavailableReason?: string; defaultOn?: boolean; note?: string; engineBytes?: number; options: SetupOption[] }>
  freeDiskBytes: number | null
}
export type SetupSelection = Partial<Record<SetupComponentId, { install: boolean; modelId: string }>>
export type SetupProgress = { component: SetupComponentId; status: 'running' | 'done' | 'error'; receivedBytes?: number; totalBytes?: number; message?: string }

export type ShellDataEvent = { id: string; data: string }
export type ShellExitEvent = { id: string; exitCode: number; signal?: number }

export interface LlamaModelInfo {
  id: string
  label: string
  repo: string
  filename: string
  approxSizeBytes: number
  description: string
  custom?: boolean
}

export interface LlamaStatus {
  supported: boolean
  binaryReady: boolean
  running: boolean
  enabled: boolean
  provisioned: boolean
  port?: number
  activeModelId: string
  downloadedModelIds: string[]
  models: LlamaModelInfo[]
}

/** The options of a file dialog that the page uses. */
export type OpenDialogOptions = {
  title?: string
  defaultPath?: string
  filters?: Array<{ name: string; extensions: string[] }>
  properties?: Array<'openFile' | 'openDirectory' | 'multiSelections'>
}

/** What a file dialog answers: nothing chosen, or the paths. */
export type OpenDialogResult = { canceled: boolean; filePaths: string[] }

/** Where the in-process host listens, and the token its routes need. */
export type Backend = { origin: string; token: string }
