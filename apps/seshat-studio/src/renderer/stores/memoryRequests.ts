import { create } from 'zustand'
import { api } from '@renderer/api/client'

// Memories to confirm (14.18d2b): what the extraction after a turn asks about or says it replaced, shown under the
// conversation, and every memory still to confirm, which the Memories page lists and its entry marks with a dot.

/** A memory as `/memories` gives it. */
export type HostMemory = {
  id: string
  type: string
  key: string
  value: string
  category?: string
  origin?: 'stated' | 'inferred' | 'source'
  origin_source?: string | null
  status?: 'active' | 'superseded' | 'retired' | 'pending'
  /** Whose it is: the person's, or a project's (14.18g). */
  scope?: { kind: 'user' | 'project' | 'agent'; id: string }
  importance: number
  source?: string
  created_at: number
  updated_at: number
}

/** A memory in place of another, or that would be; `old` is null when it is gone. */
export type MemoryChange = { new: HostMemory; old: HostMemory | null }

type SessionRequests = { toConfirm: MemoryChange[]; replaced: MemoryChange[] }

/** The longest the page waits for the extraction after a turn, as the host allows. */
const WAIT_MS = 60_000

type MemoryRequestsState = {
  /** What each conversation's last extraction asks or says, until answered or dismissed. */
  bySession: Record<string, SessionRequests>
  /** Every memory still to confirm. */
  pending: MemoryChange[]
  /** Asks the host what the extraction after this conversation's turn asks or says (it waits for it to end). */
  afterTurn: (sessionId: string) => Promise<void>
  /** Settles a memory to confirm, here and wherever it is shown. */
  resolve: (memoryId: string, keep: 'new' | 'old') => Promise<void>
  /** Hides what a conversation was told was replaced. */
  dismissReplaced: (sessionId: string) => void
  /** Reads every memory still to confirm. */
  loadPending: () => Promise<void>
}

const withoutMemory = (changes: MemoryChange[], memoryId: string) => changes.filter((change) => change.new.id !== memoryId)

export const useMemoryRequests = create<MemoryRequestsState>((set, get) => ({
  bySession: {},
  pending: [],

  afterTurn: async (sessionId) => {
    try {
      const found = await api.get<{ to_confirm: MemoryChange[]; replaced: MemoryChange[] }>(
        `/sessions/${encodeURIComponent(sessionId)}/memory-requests?wait_ms=${WAIT_MS}`
      )
      if (found.to_confirm.length === 0 && found.replaced.length === 0) return
      set((state) => ({ bySession: { ...state.bySession, [sessionId]: { toConfirm: found.to_confirm, replaced: found.replaced } } }))
      if (found.to_confirm.length > 0) void get().loadPending()
    } catch {
      // Memory is a help, not the turn: a request that fails leaves the memory to confirm on the Memories page.
    }
  },

  resolve: async (memoryId, keep) => {
    await api.post(`/memories/${encodeURIComponent(memoryId)}/resolve`, { keep })
    set((state) => ({
      pending: withoutMemory(state.pending, memoryId),
      bySession: Object.fromEntries(
        Object.entries(state.bySession).map(([id, requests]) => [id, { ...requests, toConfirm: withoutMemory(requests.toConfirm, memoryId) }])
      )
    }))
  },

  dismissReplaced: (sessionId) => {
    set((state) => {
      const requests = state.bySession[sessionId]
      if (!requests) return state
      return { bySession: { ...state.bySession, [sessionId]: { ...requests, replaced: [] } } }
    })
  },

  loadPending: async () => {
    try {
      const found = await api.get<{ changes: MemoryChange[] }>('/memories/pending')
      set({ pending: found.changes ?? [] })
    } catch {
      // Left as it was: the dot shows what was last known.
    }
  }
}))
