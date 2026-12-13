import { create } from 'zustand'
import { api } from '@renderer/api/client'

// The projects as the host keeps them (14.9h): the Projects page, its project page and the sidebar read them here. Before, the page kept
// them in the window's browser storage, which the host never saw, a dev window and the installed app did not share, and a Studio killed
// lost the last writes of.

/** A project as the host's `/projects` routes give it. */
export type HostProject = {
  id: string
  name: string
  path: string
  description: string
  tags: string[]
  color: string | null
  pinned: boolean
  archived: boolean
  session_count: number
  last_active_at: number | null
}

/** What changes in a project; a field left out stays as it is. */
export type ProjectChange = Partial<Pick<HostProject, 'name' | 'description' | 'tags' | 'pinned' | 'archived'>> & { color?: string }

/** Where the page kept its projects before 14.9h: read once, sent to the host, then removed. */
const OLD_STORAGE_KEY = 'seshat.projects.v1'

type ProjectsState = {
  projects: HostProject[]
  loaded: boolean
  /** Reads the projects again (and, the first time, moves the ones the browser storage still holds into the host). */
  load: () => Promise<void>
  /** Registers a folder; the folder registered already is the same project. */
  add: (path: string, name?: string) => Promise<HostProject>
  /** Changes a project: shown at once, then kept by the host (the list is read again if the host refuses). */
  update: (id: string, change: ProjectChange) => Promise<void>
  /** Forgets a project (its folder is left alone); refused while a conversation is in it. */
  remove: (id: string) => Promise<void>
  /** Changes the project of a folder, registering the folder first when the host does not list it yet. */
  save: (project: { id: string; rootPath: string }, change: ProjectChange) => Promise<void>
}

let moved = false

type OldProject = { rootPath?: unknown; name?: unknown; description?: unknown; tags?: unknown; color?: unknown; pinned?: unknown; archived?: unknown }

function readOldProjects(): OldProject[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(OLD_STORAGE_KEY) || '[]')
    return Array.isArray(parsed) ? parsed.filter((item): item is OldProject => typeof item?.rootPath === 'string') : []
  } catch {
    return []
  }
}

/** Sends the projects of the browser storage to the host, each with what the person said of it; a folder gone is skipped. */
async function moveOldProjects() {
  const old = readOldProjects()
  for (const item of old) {
    try {
      const project = await api.post<HostProject>('/projects', { path: item.rootPath, name: typeof item.name === 'string' ? item.name : '' })
      const change: ProjectChange = {}
      if (typeof item.description === 'string' && item.description.trim()) change.description = item.description
      if (Array.isArray(item.tags)) change.tags = item.tags.filter((tag): tag is string => typeof tag === 'string')
      if (typeof item.color === 'string') change.color = item.color
      if (item.pinned === true) change.pinned = true
      if (item.archived === true) change.archived = true
      if (Object.keys(change).length > 0) await api.patch(`/projects/${encodeURIComponent(project.id)}`, change).catch(() => {})
    } catch (err) {
      console.warn(`The project at ${String(item.rootPath)} was not moved to the host:`, err)
    }
  }
  try {
    localStorage.removeItem(OLD_STORAGE_KEY)
  } catch {
    // nothing more to do: the key is read again next time and the folders are found registered
  }
}

export const useProjectsStore = create<ProjectsState>()((set, get) => ({
  projects: [],
  loaded: false,
  load: async () => {
    if (!moved) {
      moved = true
      await moveOldProjects()
    }
    const { projects } = await api.get<{ projects: HostProject[] }>('/projects')
    set({ projects, loaded: true })
  },
  add: async (path, name) => {
    const project = await api.post<HostProject>('/projects', { path, name: name ?? '' })
    set({ projects: [...get().projects.filter((item) => item.id !== project.id), project] })
    return project
  },
  update: async (id, change) => {
    set({
      projects: get().projects.map((item) =>
        item.id === id ? { ...item, ...change, color: change.color === undefined ? item.color : change.color || null } : item
      )
    })
    try {
      const project = await api.patch<HostProject>(`/projects/${encodeURIComponent(id)}`, change)
      set({ projects: get().projects.map((item) => (item.id === id ? project : item)) })
    } catch (err) {
      await get().load().catch(() => {})
      throw err
    }
  },
  remove: async (id) => {
    await api.delete(`/projects/${encodeURIComponent(id)}`)
    set({ projects: get().projects.filter((item) => item.id !== id) })
  },
  save: async (project, change) => {
    const known = get().projects.some((item) => item.id === project.id)
    const id = known ? project.id : (await get().add(project.rootPath)).id
    await get().update(id, change)
  }
}))
