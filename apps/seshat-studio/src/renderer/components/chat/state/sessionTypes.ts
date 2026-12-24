import type { TurnTiming } from '@renderer/lib/turnTiming'
import type { Message, PlanDocument, ToolApproval, ToolPromptRequest } from '@renderer/api/types'
import type { ChatAttachment } from '@renderer/components/chat/attachments/attachmentTypes'
import type { PendingAuthorization } from '@renderer/lib/authorization'

export type { ChatAttachment }

export type ChatSession = {
  id: string
  title: string
  messages: Message[]
  // Messages a compaction removed from the model's context, oldest first; shown above `messages` (see
  // lib/compactedHistory.ts). Only set when the session was loaded from the server.
  archivedMessages?: Message[]
  createdAt: string
  updatedAt?: string
  providerSettingId?: string
  providerLabel?: string
  modelId?: string
  modelLabel?: string
  permissionMode?: string
  executionOrigin?: string
  source?: string
  workspacePath?: string
  projectPath?: string
  draftPrompt?: string
  /** The draft is put in the input and left to the person to send, in a conversation with no message too. */
  draftOnly?: boolean
  // Sent at once even in a conversation already begun (the dashboard's "Propose" button).
  draftSend?: boolean
  draftAgentSlug?: string
  draftFileIds?: string[]
  draftAttachments?: ChatAttachment[]
  planArtifact?: string
  plans?: Record<string, PlanDocument>
}

export type StreamingBlock =
  | { type: 'text'; index: number; text: string }
  | { type: 'thinking'; index: number; thinking: string }
  | {
      type: 'tool_use'
      index: number
      id: string
      name: string
      input: Record<string, unknown>
      metadata?: Record<string, unknown>
      _status?: 'pending' | 'running' | 'awaiting_approval' | 'completed' | 'failed'
      _result?: { content: string; isError: boolean; durationMs?: number; metadata?: Record<string, unknown> }
      _approval?: ToolApproval
      _prompt?: ToolPromptRequest
      _later?: ToolPromptRequest[]
      _partialInput?: string
      _message?: string
    }

export type ToolActivity = {
  toolName: string
  stage: 'pending' | 'running' | 'completed' | 'failed'
  message?: string
  startedAt: number
  endedAt?: number
}

export type PendingPermission = ToolApproval

export type SubagentState = {
  toolUseId: string
  agentId?: string
  agentType: string
  task: string
  status: 'running' | 'completed' | 'failed'
  streaming: StreamingBlock[]
  messages: Message[]
  turnNumber: number
  inputTokens: number
  outputTokens: number
  activeTool: ToolActivity | null
  isThinking: boolean
  startedAt: number
  endedAt?: number
  /** The time it worked before it was last resumed (a message after it ended): its time counts on from there. */
  priorMs?: number
  error?: string
  result?: string
  /** The session the host keeps its whole conversation in (14.15), once it ended. */
  childSessionId?: string
}

export type AgentState = {
  executionMode: 'execute' | 'plan' | 'pair_programming'
  turnNumber: number
  inputTokens: number
  outputTokens: number
  activeTool: ToolActivity | null
  activityLog: ToolActivity[]
  isThinking: boolean
  pendingPermission: PendingPermission | null
  // The permissions the host asks for itself and that wait for the person, oldest first (lib/authorization.ts). They
  // are no part of the answer being written: they leave no row in the conversation.
  authorizations: PendingAuthorization[]
  stage: { stage: string; label: string } | null
  // The size of the context as the runtime last reported it (context.usage), updated during a turn: at the start of
  // every iteration and when a response arrives. Null before any report, and after a compaction until the next one.
  liveContext: LiveContext | null
  // How long the last completed turn took (see lib/turnTiming.ts). Null before the first one.
  lastTurnTiming: TurnTiming | null
  // Why the last turn ended, as the host said (`stop_reason`); the page shows a notice for a limit. Null while a turn runs.
  lastStopReason: string | null
  // The model the turn went over to when the first failed for good (`model.fallback`); null until then and when a new turn starts.
  fellBackTo: string | null
}

type LiveContext = {
  used: number
  window: number
  autoCompactAt: number
  // Text streamed in the turn when this figure was reported, the base for estimating what is written after it.
  atChars?: number
}

export function defaultAgentState(): AgentState {
  return {
    executionMode: 'execute',
    turnNumber: 0,
    inputTokens: 0,
    outputTokens: 0,
    activeTool: null,
    activityLog: [],
    isThinking: false,
    pendingPermission: null,
    authorizations: [],
    stage: null,
    liveContext: null,
    lastTurnTiming: null,
    lastStopReason: null,
    fellBackTo: null,
  }
}
