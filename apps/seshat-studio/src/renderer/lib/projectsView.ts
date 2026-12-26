import { i18n } from '@renderer/i18n'
import type { ProjectSummary } from './projects'

export type ProjectTab = 'all' | 'recent' | 'pinned' | 'active' | 'archived'
export type ProjectSort = 'recent' | 'name-asc' | 'name-desc' | 'sessions'

export const PROJECT_TABS: ReadonlyArray<ProjectTab> = ['all', 'recent', 'pinned', 'active', 'archived']

export const PROJECT_SORTS: ReadonlyArray<ProjectSort> = ['recent', 'name-asc', 'name-desc', 'sessions']

/** A project is recent when it was active in the last week. */
export const RECENT_DAYS = 7
const DAY_MS = 86_400_000

function isRecent(project: ProjectSummary, now: number): boolean {
  if (!project.lastActiveAt) return false
  const at = Date.parse(project.lastActiveAt)
  return !Number.isNaN(at) && now - at <= RECENT_DAYS * DAY_MS
}

/** The projects a tab holds. Archived ones are only in their own tab: every other tab is about what is still in use. */
export function inTab(project: ProjectSummary, tab: ProjectTab, now: number): boolean {
  if (tab === 'archived') return project.archived
  if (project.archived) return false
  switch (tab) {
    case 'all':
      return true
    case 'recent':
      return isRecent(project, now)
    case 'pinned':
      return project.pinned
    case 'active':
      return project.activeSessionCount > 0
  }
}

export function countTabs(projects: ProjectSummary[], now: number): Record<ProjectTab, number> {
  const counts: Record<ProjectTab, number> = { all: 0, recent: 0, pinned: 0, active: 0, archived: 0 }
  for (const tab of PROJECT_TABS) counts[tab] = projects.filter((project) => inTab(project, tab, now)).length
  return counts
}

/** Every word of the search has to be found in the name, the folder, the description or a tag. */
function matches(project: ProjectSummary, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return true
  const haystack = [project.name, project.rootPath, project.description, ...project.tags].join('\n').toLowerCase()
  return words.every((word) => haystack.includes(word))
}

const byName = (a: ProjectSummary, b: ProjectSummary) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' })

/** The projects of a tab that match the search, pinned ones first, then in the order asked. The list it is given is left as it was. */
export function arrangeProjects(projects: ProjectSummary[], view: { tab: ProjectTab; query: string; sort: ProjectSort }, now: number): ProjectSummary[] {
  return projects
    .filter((project) => inTab(project, view.tab, now) && matches(project, view.query))
    .sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
      switch (view.sort) {
        case 'name-asc':
          return byName(a, b)
        case 'name-desc':
          return byName(b, a)
        case 'sessions':
          return b.sessionCount - a.sessionCount || byName(a, b)
        case 'recent':
          return (b.lastActiveAt ?? '').localeCompare(a.lastActiveAt ?? '') || byName(a, b)
      }
    })
}

/** "2 hours ago", for the last activity of a project; empty when there was none. */
export function relativeTime(iso: string | null, now: number): string {
  if (!iso) return ''
  const at = Date.parse(iso)
  if (Number.isNaN(at)) return ''
  const seconds = Math.max(0, Math.floor((now - at) / 1000))
  if (seconds < 60) return i18n.t('shell:pages.projects.justNow')
  const format = new Intl.RelativeTimeFormat(i18n.language || 'en', { numeric: 'always' })
  const unit = (count: number, name: Intl.RelativeTimeFormatUnit) => format.format(-count, name)
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60) return unit(minutes, 'minute')
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return unit(hours, 'hour')
  const days = Math.floor(hours / 24)
  if (days < 7) return unit(days, 'day')
  if (days < 30) return unit(Math.floor(days / 7), 'week')
  if (days < 365) return unit(Math.floor(days / 30), 'month')
  return unit(Math.floor(days / 365), 'year')
}

/** "128 files", "5000+ files": the count of a folder, which stops at a limit. */
export function fileCountLabel(count: number | undefined, capped: boolean): string {
  if (count === undefined) return i18n.t('shell:pages.projects.filesUnknown')
  return i18n.t(capped ? 'shell:pages.projects.filesCapped' : 'shell:pages.projects.files', { count })
}

/** Tags as typed ("data, analyse  immobilier"): split on commas, trimmed, without doubles. */
export function parseTags(text: string): string[] {
  return [...new Set(text.split(/[,;\n]/).map((tag) => tag.trim()).filter(Boolean))]
}
