import { describe, expect, it } from 'vitest'
import type { ChatSession } from '@renderer/stores/session'
import { selectRecentSessions } from './projects'

const session = (id: string, source?: string, projectPath?: string) => ({ id, source, projectPath, createdAt: '2026-12-23T00:00:00Z', updatedAt: '2026-12-23T00:00:00Z' }) as ChatSession
const all = [session('chat'), session('projectChat', undefined, 'D:/p'), session('analysis', 'analytics', 'D:/p'), session('other', 'analytics', 'D:/q'), session('flow', 'workflow:x')]
const ids = (found: ChatSession[]) => found.map((s) => s.id).sort()

describe('the sessions a list shows', () => {
  it('keeps conversations and analyses apart', () => {
    expect(ids(selectRecentSessions(all, null, 12, 'chat'))).toEqual(['chat'])
    expect(ids(selectRecentSessions(all, 'D:/p', 12, 'chat'))).toEqual(['projectChat'])
  })

  it('lists the analyses of the open project, or of every project with none open', () => {
    expect(ids(selectRecentSessions(all, null, 12, 'analysis'))).toEqual(['analysis', 'other'])
    expect(ids(selectRecentSessions(all, 'D:/p', 12, 'analysis'))).toEqual(['analysis'])
  })

  it('shows both on a project’s page', () => {
    expect(ids(selectRecentSessions(all, 'D:/p'))).toEqual(['analysis', 'projectChat'])
  })
})
