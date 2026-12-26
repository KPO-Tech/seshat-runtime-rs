import type { ChatSession } from '@renderer/stores/session'
import type { HostProject } from '@renderer/stores/projects'
import { isAnalysis } from '@renderer/lib/analyticsHome'

// The colours a project can take, for the tile of its card. The first one follows the accent of the theme.
export const PROJECT_COLORS = ['orange', 'blue', 'purple', 'green', 'yellow', 'gray'] as const
export type ProjectColor = (typeof PROJECT_COLORS)[number]

function isProjectColor(value: unknown): value is ProjectColor {
  return typeof value === 'string' && (PROJECT_COLORS as readonly string[]).includes(value)
}

/** What the edit dialog gives back about a project. */
export type ProjectDetails = {
  name?: string
  description?: string
  tags?: string[]
  color?: ProjectColor
  pinned?: boolean
  archived?: boolean
}

export type ProjectSummary = {
  id: string
  name: string
  rootPath: string
  sessionCount: number
  lastActiveAt: string | null
  description: string
  tags: string[]
  color: ProjectColor
  pinned: boolean
  archived: boolean
  /** How many of its conversations are writing an answer right now. */
  activeSessionCount: number
  /** The conversation of the project that was last active, to go on with. */
  lastSessionId: string | null
}

// A project that was never given a colour takes one from its path, so the same folder looks the same every time and a page of projects
// is not a page of one colour. Grey is left to be chosen.
export function defaultProjectColor(rootPath: string): ProjectColor {
  let hash = 0
  for (const char of normalizeProjectPath(rootPath).toLowerCase()) hash = (hash * 31 + char.charCodeAt(0)) >>> 0
  return PROJECT_COLORS[hash % (PROJECT_COLORS.length - 1)]
}

export function normalizeProjectPath(path: string): string {
  return path.trim().replace(/[\\/]+$/, '')
}

function basenameOfPath(path: string): string {
  const normalized = normalizeProjectPath(path)
  const segments = normalized.split(/[\\/]+/).filter(Boolean)
  return segments.at(-1) || normalized
}

// The id a folder's project had before the host kept them (14.9h): still given to a session's folder the host does not list yet, and
// read in an address written then (`/projects/path-...`).
export function projectIdForPath(path: string): string {
  return `path-${normalizeProjectPath(path).toLowerCase()}`
}

// The sidebar's Recents are scoped to a project when the current URL points at
// one (?project=, /projects/:id or /conversation/:id of a project session).
export function resolveProjectContextPath(
  params: { projectParam: string | null; projectRouteId?: string; conversationRouteId?: string },
  sessions: ChatSession[],
  stored: HostProject[]
): string | null {
  if (params.projectParam) return params.projectParam
  if (params.projectRouteId) {
    const decodedId = decodeURIComponent(params.projectRouteId)
    return findStoredProject(stored, decodedId)?.path
      || sessions.find((s) => s.projectPath && projectIdForPath(s.projectPath) === decodedId)?.projectPath
      || null
  }
  if (params.conversationRouteId) {
    return sessions.find((s) => s.id === params.conversationRouteId)?.projectPath || null
  }
  return null
}

/** The host's project `id`, or, for an address written before 14.9h (`path-<folder>`), the project of that folder. */
export function findStoredProject(stored: HostProject[], id: string): HostProject | undefined {
  return stored.find((item) => item.id === id) ?? stored.find((item) => projectIdForPath(item.path) === id)
}

// Chat sessions for the Recents list: no knowledge one-offs, and only
// those of the current project (or the ones outside any project).
// `kind` keeps conversations and analyses apart (phase 33): the tasks panel shows one or the other, a project's page both. Analyses are
// listed from every project: Analytics is one place.
export function selectRecentSessions(sessions: ChatSession[], projectContextPath: string | null, limit = 12, kind: 'all' | 'chat' | 'analysis' = 'all'): ChatSession[] {
  return sessions
    .filter((s) => s.source !== 'knowledge' && !s.source?.startsWith('workflow:'))
    .filter((s) => kind === 'all' || isAnalysis(s) === (kind === 'analysis'))
    .filter((s) => {
      // Analyses follow the project one is in; with none, all of them are listed.
      if (!projectContextPath) return kind === 'analysis' || !s.projectPath
      return normalizeProjectPath(s.projectPath ?? '').toLowerCase() === normalizeProjectPath(projectContextPath).toLowerCase()
    })
    .sort((a, b) => new Date(b.updatedAt || b.createdAt).getTime() - new Date(a.updatedAt || a.createdAt).getTime())
    .slice(0, limit)
}

// Every project worth showing on the Projects page: the host's (14.9h), with what the sessions in their folder say (how many, the last
// active, the ones answering now). A session whose folder the host does not list yet (the list is still being read) shows its folder as
// a project of its own, as before, so a project never has to be "created" first to show up here.
export function listProjects(stored: HostProject[], sessions: ChatSession[], streaming: Record<string, boolean> = {}): ProjectSummary[] {
  const byPath = new Map<string, ProjectSummary>()
  const key = (path: string) => normalizeProjectPath(path).toLowerCase()

  for (const project of stored) {
    byPath.set(key(project.path), {
      id: project.id,
      name: project.name.trim() || basenameOfPath(project.path),
      rootPath: normalizeProjectPath(project.path),
      sessionCount: 0,
      lastActiveAt: null,
      description: project.description.trim(),
      tags: project.tags,
      color: isProjectColor(project.color) ? project.color : defaultProjectColor(project.path),
      pinned: project.pinned,
      archived: project.archived,
      activeSessionCount: 0,
      lastSessionId: null,
    })
  }

  for (const session of sessions) {
    if (!session.projectPath) continue
    const activeAt = session.updatedAt || session.createdAt
    let project = byPath.get(key(session.projectPath))
    if (!project) {
      project = {
        id: projectIdForPath(session.projectPath),
        name: basenameOfPath(session.projectPath),
        rootPath: normalizeProjectPath(session.projectPath),
        sessionCount: 0,
        lastActiveAt: null,
        description: '',
        tags: [],
        color: defaultProjectColor(session.projectPath),
        pinned: false,
        archived: false,
        activeSessionCount: 0,
        lastSessionId: null,
      }
      byPath.set(key(session.projectPath), project)
    }
    project.sessionCount += 1
    if (streaming[session.id]) project.activeSessionCount += 1
    if (!project.lastActiveAt || activeAt > project.lastActiveAt) {
      project.lastActiveAt = activeAt
      project.lastSessionId = session.id
    }
  }

  return [...byPath.values()].sort((a, b) => (b.lastActiveAt ?? '').localeCompare(a.lastActiveAt ?? ''))
}
