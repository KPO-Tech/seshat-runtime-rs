import { describe, expect, it } from 'vitest'
import { latestOf, workflowSource } from './useWorkflowAgent'

describe('the conversation of a workflow\'s agent', () => {
  const sessions = [
    { session_id: 'a', created_at: 1, updated_at: 5, source: 'workflow:idea_to_pr' },
    { session_id: 'b', created_at: 2, updated_at: 9, source: 'workflow:idea_to_pr' },
    { session_id: 'c', created_at: 3, updated_at: 20, source: 'workflow:quick_change' },
    { session_id: 'd', created_at: 4, updated_at: 30 }
  ]

  it('is kept with its workflow by the session\'s source', () => {
    expect(workflowSource('idea_to_pr')).toBe('workflow:idea_to_pr')
  })

  it('finds the newest session of a workflow, and none for a workflow that has none', () => {
    expect(latestOf(sessions, 'idea_to_pr')).toBe('b')
    expect(latestOf(sessions, 'quick_change')).toBe('c')
    expect(latestOf(sessions, 'other')).toBeNull()
    expect(latestOf([], 'idea_to_pr')).toBeNull()
  })

  it('falls back to the creation time when a session was never updated', () => {
    expect(latestOf([{ session_id: 'x', created_at: 1, source: 'workflow:w' }, { session_id: 'y', created_at: 2, source: 'workflow:w' }], 'w')).toBe('y')
  })
})
