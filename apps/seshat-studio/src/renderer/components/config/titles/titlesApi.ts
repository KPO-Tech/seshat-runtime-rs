import { api } from '@renderer/api/client'

export type TitleModelInfo = {
  id: string
  name: string
  repo: string
  quantisation: string
  file: string
  size: number
  downloaded: boolean
  download: { state: 'running' | 'failed' | 'cancelled' | 'done'; downloaded: number; total: number; error: string | null } | null
}

export type TitlesStatus = {
  enabled: boolean
  model: string
  models: TitleModelInfo[]
  chat_fallback: boolean
  engine_installed: boolean
  running: boolean
  error: string | null
}

export const fetchTitles = () => api.get<TitlesStatus>('/titles')
export const saveTitles = (params: { enabled?: boolean; model?: string }) => api.put<TitlesStatus>('/titles', params)
export const downloadTitleModel = (id: string) => api.post<unknown>(`/titles/models/${encodeURIComponent(id)}`, {})
export const deleteTitleModel = (id: string) => api.delete<unknown>(`/titles/models/${encodeURIComponent(id)}`)
export const tryTitle = (text: string) => api.post<{ title: string }>('/titles/test', { text })

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return ''
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(1)} GB`
  return `${Math.round(bytes / 1_000_000)} MB`
}
