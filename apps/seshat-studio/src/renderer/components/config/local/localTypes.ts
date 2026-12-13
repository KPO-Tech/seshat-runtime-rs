export type LocalEngineModel = { name: string; size: number | null; context_max: number | null; parameters: number | null }

/** One engine of this machine (Ollama, llama.cpp, vLLM) and whether it answers. */
export type LocalEngine = {
  id: 'ollama' | 'llamacpp' | 'vllm'
  name: string
  url: string
  running: boolean
  version: string | null
  models: LocalEngineModel[]
}

export type Machine = {
  ram_total: number
  ram_available: number
  disk_free: number | null
  cpu_name: string
  cpu_cores: number | null
  cpu_threads: number
}

/** A graphics card. The memory is absent when it cannot be read (only the name is known then). */
export type Gpu = {
  name: string
  vendor: 'nvidia' | 'amd' | 'intel' | 'unknown'
  vram_total: number | null
  vram_free: number | null
  driver: string | null
  compute: string | null
  cuda: string | null
}

export type Hardware = { machine: Machine; gpus: Gpu[] }

export type HubRepo = { id: string; downloads: number; likes: number; gated: boolean }

export type Fit = 'fits' | 'tight' | 'too_big'

export type HubVariant = {
  quantisation: string | null
  projector: boolean
  size: number
  parts: number
  file: string | null
  fit: Fit
  gpu_fit: Fit | null
}

export type DownloadState = 'running' | 'done' | 'failed' | 'cancelled'

export type ModelDownload = {
  id: string
  repo: string
  quantisation: string | null
  state: DownloadState
  downloaded: number
  total: number
  file: string
  error: string | null
  path: string | null
  parts: number
  sha256: string | null
}

/** An import of a finished download into Ollama. */
export type OllamaImport = { id: string; name: string; state: DownloadState; status: string; error: string | null }

/** The llama-server this app started. */
export type LlamaServer = {
  running: boolean
  ready: boolean
  model: string | null
  model_id: string | null
  port: number
  error: string | null
  log: string | null
  /** llama-server is installed (the program exists). */
  installed: boolean
  /** The model it ran last, when that file is still there: what a restart starts. */
  last_model: string | null
  autostart: boolean
  /** The model files in the models folder: what can be run. */
  models: { name: string; path: string; size: number }[]
}

/** One model on this machine, wherever it is: Ollama's, a file of the models folder, or both. */
export type LocalModelEntry = {
  name: string
  engines: Array<'ollama' | 'llamacpp'>
  origin: 'huggingface' | 'ollama' | 'local'
  repo: string | null
  /** What the host uses it for besides chatting. */
  purpose: 'titles' | null
  size: number
  quantisation: string | null
  family: string | null
  parameters: string | null
  context_max: number | null
  embedding_size: number | null
  capabilities: string[]
  /** The file in the models folder, as the key to delete it by. */
  file: string | null
  /** The name in Ollama, as the key to delete it by. */
  ollama_name: string | null
  running: boolean
}

/** A download of a model by Ollama. */
export type OllamaPull = { name: string; state: DownloadState; status: string; total: number; completed: number; error: string | null }

export type LocalSettings = { models_dir: string; llama_server_path: string; llama_autostart: boolean }

/** A build of llama.cpp on offer for this machine. */
export type InstallOption = { id: 'cuda' | 'vulkan' | 'cpu' | 'metal'; detail: string | null; size: number; recommended: boolean }

export type InstallPlan = { tag: string; options: InstallOption[]; installed: string | null }

export type InstallStatus = {
  state: DownloadState | null
  step: 'downloading' | 'unpacking' | 'checking' | 'done' | ''
  choice: string | null
  tag: string | null
  downloaded: number
  total: number
  error: string | null
  path: string | null
}
