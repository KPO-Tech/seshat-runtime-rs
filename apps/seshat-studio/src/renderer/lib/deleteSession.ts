import { api } from '@renderer/api/client'
import { useSessionStore } from '@renderer/stores/session'
import { useUIStore } from '@renderer/stores/ui'

// The sessions deleted in this window: a detail that was in flight when one was deleted must not bring it back.
const deleted = new Set<string>()

/** Whether this window deleted the session `id`. */
export function wasDeleted(id: string): boolean {
  return deleted.has(id)
}

// Shared by Sidebar.tsx (recent-chat menu) and Conversation.tsx (the "•••"
// conversation menu) so the delete + cleanup sequence lives in one place.
// Callers handle their own post-delete navigation.
export async function deleteSession(id: string): Promise<void> {
  await api.delete(`/sessions/${id}`)
  deleted.add(id)
  useSessionStore.getState().removeSession(id)
  useUIStore.getState().closeRightPanelsForSession(id)
}
