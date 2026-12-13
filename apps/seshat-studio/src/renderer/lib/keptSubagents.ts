import { api } from '@renderer/api/client'
import type { Session } from '@renderer/api/types'
import { normalizeSessionMessages } from '@renderer/lib/chat'
import { useSessionStore } from '@renderer/stores/session'

// The sub-agents the host keeps with a conversation (14.15): each a session of its own, linked to the call that started
// it. Read when a conversation opens, they fill the cards and the sub-agent panel after a restart, when no live stream
// is there to say what a child did.

/** A kept sub-agent, as `GET /sessions/{id}/subagents` gives it. */
type KeptSubagent = {
  session_id: string
  tool_use_id: string
  agent_type: string
  task: string
  status: 'finished' | 'stopped' | 'failed'
  error: string | null
  turns: number
  started_at: number
  input_tokens: number
  output_tokens: number
  created_at: number
  updated_at: number
  message_count: number
}

/** Fills the state of the conversation's sub-agents from what the host kept; a child seen live keeps its own state. */
export async function loadKeptSubagents(sessionId: string): Promise<void> {
  const { subagents } = await api.get<{ subagents: KeptSubagent[] }>(`/sessions/${encodeURIComponent(sessionId)}/subagents`)
  const store = useSessionStore.getState()
  for (const kept of subagents) {
    const live = store.getSubagent(sessionId, kept.tool_use_id)
    if (live) {
      // Seen in this window: its stream says more; only the link to its kept conversation is added.
      store.upsertSubagent(sessionId, kept.tool_use_id, { childSessionId: kept.session_id })
      continue
    }
    store.upsertSubagent(sessionId, kept.tool_use_id, {
      agentType: kept.agent_type || 'agent',
      task: kept.task,
      status: kept.status === 'finished' ? 'completed' : 'failed',
      error: kept.error ?? undefined,
      turnNumber: kept.turns,
      inputTokens: kept.input_tokens,
      outputTokens: kept.output_tokens,
      startedAt: kept.started_at * 1000,
      endedAt: kept.updated_at * 1000,
      childSessionId: kept.session_id
    })
  }
}

/** Reads a kept sub-agent's whole conversation, for its panel. */
export async function loadKeptSubagentMessages(sessionId: string, toolUseId: string, childSessionId: string): Promise<void> {
  const detail = await api.get<Session>(`/sessions/${encodeURIComponent(childSessionId)}`)
  useSessionStore.getState().upsertSubagent(sessionId, toolUseId, { messages: normalizeSessionMessages(detail.messages ?? []) })
}
