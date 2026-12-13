import { api } from '@renderer/api/client'
import type { LocalModelEntry, OllamaPull, InstallPlan, InstallStatus, Hardware, HubRepo, HubVariant, LlamaServer, LocalEngine, LocalSettings, ModelDownload, OllamaImport, Machine, Gpu } from './localTypes'

export async function fetchEngines() {
  const result = await api.get<{ engines: LocalEngine[] }>('/local/engines')
  return result.engines ?? []
}

export function fetchHardware() {
  return api.get<Hardware>('/local/machine')
}

export function fetchLocalSettings() {
  return api.get<LocalSettings>('/local/settings')
}

/** Any field may be given alone; the token is never given back. */
export function saveLocalSettings(params: { models_dir?: string; llama_server_path?: string; llama_autostart?: boolean; hub_token?: string }) {
  return api.put<LocalSettings>('/local/settings', params)
}

export async function searchHub(query: string) {
  const result = await api.get<{ repos: HubRepo[] }>(`/local/models/search?q=${encodeURIComponent(query)}`)
  return result.repos ?? []
}

export function fetchVariants(repo: string) {
  return api.get<{ variants: HubVariant[]; machine: Machine; gpus: Gpu[] }>(`/local/models/variants?repo=${encodeURIComponent(repo)}`)
}

export function startDownload(params: { repo: string; quantisation: string; projector: boolean }) {
  return api.post<ModelDownload>('/local/downloads', params)
}

export async function fetchDownloads() {
  const result = await api.get<{ downloads: ModelDownload[] }>('/local/downloads')
  return result.downloads ?? []
}

export function cancelDownload(id: string) {
  return api.delete<{ cancelled: string }>(`/local/downloads/${id}`)
}

export function importIntoOllama(id: string) {
  return api.post<OllamaImport>(`/local/downloads/${id}/import`, {})
}

export async function fetchImports() {
  const result = await api.get<{ imports: OllamaImport[] }>('/local/imports')
  return result.imports ?? []
}

export function fetchServer() {
  return api.get<LlamaServer>('/local/server')
}

export function startServer(downloadId: string) {
  return api.post<LlamaServer>('/local/server', { download_id: downloadId })
}

/** Runs a model file of the models folder, by its name. */
export function startModel(name: string) {
  return api.post<LlamaServer>('/local/server', { model: name })
}

export function restartServer() {
  return api.post<LlamaServer>('/local/server/restart', {})
}

export function stopServer() {
  return api.delete<{ stopped: boolean }>('/local/server')
}

export function fetchInstallPlan() {
  return api.get<InstallPlan>('/local/install/plan')
}

export function fetchInstall() {
  return api.get<InstallStatus>('/local/install')
}

export function startInstall(choice: string) {
  return api.post<InstallStatus>('/local/install', { choice })
}

export function cancelInstall() {
  return api.delete<{ cancelled: boolean }>('/local/install')
}

export async function fetchLocalModels() {
  const result = await api.get<{ models: LocalModelEntry[] }>('/local/models')
  return result.models ?? []
}

/** Deletes one copy of a model: a file of the models folder, or a model of Ollama. */
export function deleteLocalModel(target: { file: string } | { ollama: string }) {
  const query = 'file' in target ? `file=${encodeURIComponent(target.file)}` : `ollama=${encodeURIComponent(target.ollama)}`
  return api.delete<{ deleted: boolean }>(`/local/models?${query}`)
}

export function startOllamaPull(name: string) {
  return api.post<OllamaPull>('/local/ollama/pull', { name })
}

export async function fetchOllamaPulls() {
  const result = await api.get<{ pulls: OllamaPull[] }>('/local/ollama/pulls')
  return result.pulls ?? []
}

export function cancelOllamaPull(name: string) {
  return api.delete<{ cancelled: boolean }>(`/local/ollama/pulls?name=${encodeURIComponent(name)}`)
}
