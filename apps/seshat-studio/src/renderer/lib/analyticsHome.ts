import type { ChatSession } from '@renderer/stores/session'
import { normalizeProjectPath, type ProjectSummary } from '@renderer/lib/projects'

// What the Analytics shortcut shows (phase 33, 33.1). An analysis is a session of a Studio project that the host marked with the source "analytics"
// when it was begun from the project's input; the shortcut lists them across projects.

/** The `source` the host keeps with a session started from Analytics. */
export const ANALYTICS_SOURCE = 'analytics'

export function isAnalysis(session: Pick<ChatSession, 'source'>): boolean {
  return session.source === ANALYTICS_SOURCE
}

export type RecentAnalysis = {
  id: string
  title: string
  projectName: string
  updatedAt: string
}

const sameFolder = (a: string, b: string) => normalizeProjectPath(a).toLowerCase() === normalizeProjectPath(b).toLowerCase()
const activeAt = (session: ChatSession) => session.updatedAt || session.createdAt
const time = (iso: string | null) => (iso ? Date.parse(iso) || 0 : 0)

/** The latest analyses across projects, with the name of the project they belong to. */
export function recentAnalyses(sessions: ChatSession[], projects: ProjectSummary[], limit = 8): RecentAnalysis[] {
  return sessions
    .filter((session) => isAnalysis(session))
    .sort((a, b) => time(activeAt(b)) - time(activeAt(a)))
    .slice(0, limit)
    .map((session) => ({
      id: session.id,
      title: session.title,
      projectName: projects.find((project) => session.projectPath && sameFolder(session.projectPath, project.rootPath))?.name ?? '',
      updatedAt: activeAt(session)
    }))
}

/** "2 hours ago" in the language of the page, from an ISO date. */
export function agoLabel(iso: string | null, now: number, locale: string): string {
  const at = iso ? Date.parse(iso) : NaN
  if (Number.isNaN(at)) return ''
  const seconds = Math.max(0, Math.floor((now - at) / 1000))
  const format = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' })
  if (seconds < 60) return format.format(0, 'second')
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60) return format.format(-minutes, 'minute')
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return format.format(-hours, 'hour')
  return format.format(-Math.floor(hours / 24), 'day')
}

/** Where the choice of project of the Analytics home is kept between visits. */
export const CHOSEN_PROJECT_KEY = 'seshat.analytics.project'

/** The project the home asks in: the one chosen before if it is still there and not archived, else none (the box stays greyed until one is chosen). */
export function chosenProject<T extends { id: string; archived: boolean }>(projects: T[], savedId: string | null): T | null {
  return projects.find((project) => project.id === savedId && !project.archived) ?? null
}
