import { api } from '@renderer/api/client'

// A project's folder as the sandbox sees it (23.1): whether commands can run there, and the repair of one whose rights are another
// account's. The host names the folder by its project.

export type ProjectFolder = {
  /** `off`: commands do not run in a sandbox. */
  state: 'off' | 'ready' | 'needs_repair' | 'refused'
  reason: string
  /** The app repaired it, and can undo that. */
  repaired: boolean
  /** It is being prepared: commands in it wait until it is. */
  preparing: boolean
}

const route = (projectId: string) => `/projects/${encodeURIComponent(projectId)}/sandbox`

export const fetchProjectFolder = (projectId: string) => api.get<ProjectFolder>(route(projectId))
/** Starts preparing the folder, so that its commands do not wait; answers at once. */
export const prepareProjectFolder = (projectId: string) => api.post<ProjectFolder>(`${route(projectId)}/prepare`)
/** Answers once the person has answered Windows' administrator prompt; `409` when they refused it. */
export const repairProjectFolder = (projectId: string) => api.post<ProjectFolder>(`${route(projectId)}/repair`)
export const undoProjectRepair = (projectId: string) => api.delete<ProjectFolder>(`${route(projectId)}/repair`)

export type FolderNotice = { kind: 'repair' } | { kind: 'refused'; reason: string } | { kind: 'preparing' } | { kind: 'repaired' }

/** What to tell the person about a folder: nothing when commands run there, except, where asked, that it was repaired. */
export function folderNotice(folder: ProjectFolder | null, withRepaired: boolean): FolderNotice | null {
  if (!folder || folder.state === 'off') return null
  if (folder.state === 'needs_repair') return { kind: 'repair' }
  if (folder.state === 'refused') return { kind: 'refused', reason: folder.reason }
  if (folder.preparing) return { kind: 'preparing' }
  return withRepaired && folder.repaired ? { kind: 'repaired' } : null
}
