import { describe, expect, it } from 'vitest'
import type { ChatSession } from '@renderer/stores/session'
import type { ProjectSummary } from '@renderer/lib/projects'
import { agoLabel, ANALYTICS_SOURCE, chosenProject, isAnalysis, recentAnalyses } from './analyticsHome'

const session = (id: string, projectPath: string | undefined, updatedAt: string, source?: string, title = id): ChatSession =>
  ({ id, title, messages: [], createdAt: updatedAt, updatedAt, source, projectPath }) as ChatSession

const project = (id: string, rootPath: string, name = id, archived = false): ProjectSummary =>
  ({ id, name, rootPath, sessionCount: 0, lastActiveAt: null, description: '', tags: [], color: 'orange', pinned: false, archived, activeSessionCount: 0, lastSessionId: null }) as ProjectSummary

describe('the Analytics home', () => {
  const projects = [project('a', 'D:\\data\\sante', 'Santé'), project('b', 'D:\\data\\vaccins', 'Vaccins'), project('c', 'D:\\data\\vide', 'Vide')]
  const sessions = [
    session('s1', 'D:\\data\\sante', '2026-12-20T10:00:00Z', ANALYTICS_SOURCE, 'Consultations'),
    session('s2', 'd:\\data\\sante\\', '2026-12-21T09:00:00Z', ANALYTICS_SOURCE, 'Coûts'),
    session('s3', 'D:\\data\\vaccins', '2026-12-19T09:00:00Z', ANALYTICS_SOURCE, 'Couverture'),
    session('s4', 'D:\\data\\vide', '2026-12-21T12:00:00Z', undefined, 'A normal chat')
  ]

  it('knows an analysis by the source the host kept', () => {
    expect(isAnalysis(sessions[0])).toBe(true)
    expect(isAnalysis(sessions[3])).toBe(false)
  })

  it('lists the latest analyses with their project, ordinary chats left out', () => {
    const recent = recentAnalyses(sessions, projects, 2)
    expect(recent.map((item) => item.id)).toEqual(['s2', 's1'])
    expect(recent[0].projectName).toBe('Santé')
  })

  it('says how long ago in the language asked', () => {
    const now = Date.parse('2026-12-21T12:00:00Z')
    expect(agoLabel('2026-12-21T10:00:00Z', now, 'en')).toBe('2 hours ago')
    expect(agoLabel('2026-12-21T10:00:00Z', now, 'fr')).toMatch(/2 h|2 heures/)
    expect(agoLabel(null, now, 'en')).toBe('')
  })
})

describe('chosenProject', () => {
  const projects = [{ id: 'a', archived: false }, { id: 'b', archived: true }]
  it('gives the project chosen before while it is there and not archived', () => {
    expect(chosenProject(projects, 'a')).toBe(projects[0])
  })
  it('gives none when nothing was chosen, it is gone or archived: the box stays greyed', () => {
    expect(chosenProject(projects, null)).toBeNull()
    expect(chosenProject(projects, 'zzz')).toBeNull()
    expect(chosenProject(projects, 'b')).toBeNull()
  })
})
