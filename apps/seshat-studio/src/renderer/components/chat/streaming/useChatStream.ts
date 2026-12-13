import { announceAgentDone, announceAgentFailed } from '@renderer/lib/agentNotice'
import { useCallback, useRef } from 'react'
import { api } from '@renderer/api/client'
import { useAuthStore } from '@renderer/stores/auth'
import { streamingToContentBlocks, useSessionStore, type ChatAttachment } from '@renderer/stores/session'
import { useUIStore } from '@renderer/stores/ui'
import { withoutAnsweredPrompts } from '@renderer/components/chat/streaming/answeredPrompts'
import { handleRuntimeEvent } from '@renderer/components/chat/streaming/runtimeEvents'
import { commitDonePayload } from '@renderer/components/chat/streaming/streamCommit'
import { useMemoryRequests } from '@renderer/stores/memoryRequests'
import { createTurnTimer } from '@renderer/lib/turnTiming'
import { errorMarkdown } from '@renderer/components/chat/streaming/streamErrors'
import { reduceStreamChunk } from '@renderer/components/chat/streaming/streamReducers'
import { StreamPresenter } from '@renderer/components/chat/streaming/streamPresenter'
import { currentToken } from '@renderer/api/client'
import { consumeBrowserStream, type RetryableError } from '@renderer/components/chat/streaming/streamTransport'
import { pollForGeneratedTitle } from '@renderer/components/chat/streaming/titlePolling'
import {
  abortController as abortSharedController,
  clearController as clearSharedController,
  clearStopRequested,
  isStopRequested,
  markStopRequested,
  registerController,
} from '@renderer/components/chat/streaming/chatControllers'
import { isUntitledSessionTitle } from '@renderer/lib/sessionTitle'
import { CANNOT_ASK_AGAIN, withoutLastAnswer } from '@renderer/components/chat/streaming/regenerate'
import type { RAGSearchResult } from '@renderer/api/types'
import type { ToolActivity } from '@renderer/stores/session'
import { useTranslation } from 'react-i18next'
import { isScrolling } from '@renderer/lib/scrollActivity'

const MAX_RETRIES = 3
const RETRY_BASE_MS = 1000
// Ceiling for "the connection looks fine but the server never responds at
// all" - distinct from the network-drop retry above, which only fires on a
// detected disconnect. Mirrors OpenHands' own 150s watchdog precedent.
const WATCHDOG_TIMEOUT_MS = 150_000
// How often the answer being written is copied into the session's messages (see scheduleSync).
const SYNC_INTERVAL_MS = 1000
const SCROLL_RETRY_MS = 200

type SendMessageOptions = {
  corpusId?: string | null
  fileIds?: string[]
  attachments?: ChatAttachment[]
  agentSlug?: string
  providerSettingId?: string | null
  modelId?: string | null
  /**
   * Ask again for the answer of the last turn: the prompt stays where it is and the new answer takes the place of the old one,
   * which the backend also takes out of the conversation. Only done when the prompt is the one that started the last turn.
   */
  regenerate?: boolean
  /** Start a run of this workflow (14.20e1) instead of a turn: its steps stream into the conversation. */
  workflow?: string
  /** Go on with the run waiting at its plan: approved, or changes with the message as the note. */
  runContinue?: { runId: string; decision: 'approve' | 'changes' | 'push' | 'merge' }
}

type UseChatStreamOptions = {
  onCompaction?: (preTokens: number, postTokens: number) => void
  onTurnSuccess?: () => void
}

export function useChatStream(sessionId: string, options?: UseChatStreamOptions) {
  const { t } = useTranslation('chat')
  const isStreaming = useSessionStore((s) => Boolean(s.isStreamingBySession[sessionId]))
  // The pending copy of the live answer into the session's messages (see SYNC_INTERVAL_MS).
  const syncTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  // Ref (not state) since options.onCompaction is a plain callback the
  // caller may pass a fresh closure for on every render - a ref sidesteps
  // re-subscribing sendMessage's useCallback (scoped to [sessionId]) on
  // every such render while still calling the latest callback.
  const onCompactionRef = useRef<(preTokens: number, postTokens: number) => void>(() => {})
  onCompactionRef.current = options?.onCompaction ?? (() => {})
  // Fires only on a genuinely successful commit (the 'done' payload path) -
  // deliberately NOT tied to isStreaming's falling edge, which also fires on
  // failure and would otherwise show a success flash on an errored turn.
  const onTurnSuccessRef = useRef<() => void>(() => {})
  onTurnSuccessRef.current = options?.onTurnSuccess ?? (() => {})

  // The send function itself, for the one case that sends again from inside a send (see regeneration below).
  const sendMessageRef = useRef<((text: string, opts?: SendMessageOptions) => Promise<void>) | null>(null)

  const sendMessage = useCallback(async (text: string, opts?: SendMessageOptions) => {
    const store = useSessionStore.getState()
    if (store.isSessionStreaming(sessionId)) return

    const prompt = text.trim()
    if (!prompt) return
    const nowIso = new Date().toISOString()

    const assistantMessageId = crypto.randomUUID()
    let userMessageId: string = crypto.randomUUID()
    const currentSession = store.sessions.find((session) => session.id === sessionId)
    // Asking again: what the conversation held before, to put back if the backend cannot take the last turn back.
    const messagesBefore = currentSession?.messages ?? []
    const regeneratedFrom = opts?.regenerate ? withoutLastAnswer(messagesBefore, prompt) : null
    let fallBackToNewTurn = false
    const isFirstMessage = Boolean(currentSession && currentSession.messages.length === 0 && isUntitledSessionTitle(currentSession.title))
    let receivedGeneratedTitle = false
    if (regeneratedFrom) {
      // The prompt does not move and the old answer goes: the new one is drawn where it was.
      userMessageId = regeneratedFrom[regeneratedFrom.length - 1].id ?? userMessageId
      store.updateSession(sessionId, { updatedAt: nowIso, messages: regeneratedFrom })
      store.updateMessage(sessionId, userMessageId, (message) => ({ ...message, status: 'sending' }))
    } else if (opts?.runContinue && opts.runContinue.decision !== 'changes') {
      // Approving a run's plan, pushing its branch or merging its pull request is not a message: the run goes on.
      store.updateSession(sessionId, { updatedAt: nowIso })
    } else {
      store.updateSession(sessionId, { updatedAt: nowIso })
      store.addMessage(sessionId, {
        id: userMessageId,
        role: 'user',
        content: [{ type: 'text', text: prompt }],
        metadata: opts?.attachments?.length ? { attachments: opts.attachments } : undefined,
        status: 'sending',
      })
    }
    store.addMessage(sessionId, { id: assistantMessageId, role: 'assistant', content: [] })
    store.setIsStreaming(sessionId, true)
    store.clearStreaming(sessionId)
    store.updateAgentState(sessionId, { isThinking: true, activeTool: null, stage: null })
    const abortController = new AbortController()
    registerController(sessionId, abortController)
    clearStopRequested(sessionId)

    // Watchdog: aborts the turn if no server activity (chunk/runtime event/done)
    // arrives within WATCHDOG_TIMEOUT_MS of the last one - covers the case where
    // the connection never drops (so the retry-on-TypeError path above never
    // triggers) but the server also never responds. Reset on every sign of life,
    // cleared in the outer `finally`.
    let watchdogTimedOut = false
    let watchdogTimer: ReturnType<typeof setTimeout> | null = null
    const resetWatchdog = () => {
      if (watchdogTimer !== null) clearTimeout(watchdogTimer)
      watchdogTimer = setTimeout(() => {
        watchdogTimedOut = true
        abortController.abort()
      }, WATCHDOG_TIMEOUT_MS)
    }
    resetWatchdog()

    // Cancel any stale sync from a prior message (defensive).
    if (syncTimerRef.current !== null) {
      clearTimeout(syncTimerRef.current)
      syncTimerRef.current = null
    }

    const token = currentToken()
    const permissionMode = useUIStore.getState().permissionMode
    let committed = false
    const turnTimer = createTurnTimer()
    let pendingTool: ToolActivity | null = null
    let targetStreaming = store.getStreaming(sessionId)

    // The answer being written is drawn from the streaming blocks (see LiveMessageItem); its copy in the session's messages is only for
    // what reads the conversation as a whole (the list of conversations, citations, the Session panel). Copying it at every frame made
    // a new list of sessions at every frame, and everything that reads that list was drawn again with each token.
    const scheduleSync = () => {
      if (syncTimerRef.current !== null) return
      const run = () => {
        // Not while the person scrolls: the copy draws the list of conversations again (see scrollActivity.ts).
        if (isScrolling()) {
          syncTimerRef.current = setTimeout(run, SCROLL_RETRY_MS)
          return
        }
        syncTimerRef.current = null
        syncAssistantPlaceholder(sessionId, assistantMessageId, useSessionStore.getState())
      }
      syncTimerRef.current = setTimeout(run, SYNC_INTERVAL_MS)
    }

    // flushSync cancels any pending sync and copies at once (used at done/error boundaries).
    const flushSync = () => {
      if (syncTimerRef.current !== null) {
        clearTimeout(syncTimerRef.current)
        syncTimerRef.current = null
      }
      syncAssistantPlaceholder(sessionId, assistantMessageId, useSessionStore.getState())
    }

    // The text being written is not copied into the session's messages: the copy draws the page and the list of conversations again,
    // and only the steps of the turn (a tool that starts or ends, see handleRuntimeEvent) and its end need it.
    const presenter = new StreamPresenter((blocks) => {
      store.setStreaming(sessionId, withoutAnsweredPrompts(blocks))
    })

    const flushPresenter = () => {
      presenter.flush(targetStreaming)
      flushSync()
    }

    try {
      let retryAttempt = 0

      while (true) {
        let streamError: unknown = null
        // Set as soon as this attempt observes any real activity from the backend
        // (a runtime event or a content chunk) — proof the agent turn is actually
        // running server-side, and possibly already executing tools with side
        // effects (bash, file writes, external API calls). Once true, a dropped
        // connection must NOT be silently retried by resubmitting the same prompt,
        // since that would start a second, duplicate agent turn on top of the
        // first one instead of resuming it (the backend has no idempotency key).
        let receivedServerActivity = false

        try {
          const runBody = opts?.workflow
            ? { workflow: opts.workflow, text: prompt }
            : opts?.runContinue
              ? { decision: opts.runContinue.decision, note: opts.runContinue.decision === 'changes' ? prompt : '' }
              : null
          const streamPath = opts?.workflow
            ? '/runs/stream'
            : opts?.runContinue
              ? `/runs/${encodeURIComponent(opts.runContinue.runId)}/continue/stream`
              : '/query/stream'
          const body = {
            ...(runBody ?? {}),
            prompt,
            session_id: sessionId,
            permission_mode: permissionMode,
            ...(opts?.corpusId ? { corpus_id: opts.corpusId } : {}),
            ...(opts?.fileIds?.length ? { file_ids: opts.fileIds } : {}),
            ...(opts?.agentSlug ? { agent_slug: opts.agentSlug } : {}),
            ...(opts?.providerSettingId ? { provider_setting_id: opts.providerSettingId } : {}),
            ...(opts?.modelId ? { model_id: opts.modelId } : {}),
            ...(regeneratedFrom ? { regenerate: true } : {}),
          }
            await consumeBrowserStream(
              body,
              token,
              abortController.signal,
              (donePayload) => {
                if (watchdogTimer !== null) clearTimeout(watchdogTimer)
                store.updateAgentState(sessionId, { lastTurnTiming: turnTimer.finish() })
                flushPresenter()
                commitDonePayload(sessionId, assistantMessageId, donePayload, store)
                openKnowledgePanel(sessionId, donePayload.rag_results)
                store.clearStreaming(sessionId)
                committed = true
                onTurnSuccessRef.current()
                announceAgentDone(sessionId)
                // The extraction runs after the turn: ask what it asks or says, once it ends (14.18d2b).
                void useMemoryRequests.getState().afterTurn(sessionId)
                flushSync()
              },
              (runtimeEvent) => {
                receivedServerActivity = true
                resetWatchdog()
                flushPresenter()
                handleRuntimeEvent(sessionId, runtimeEvent, store, (tool) => {
                  pendingTool = tool
                }, () => pendingTool, scheduleSync, onCompactionRef.current)
                targetStreaming = store.getStreaming(sessionId)
                presenter.flush(targetStreaming)
              },
              (streamEvent) => {
                receivedServerActivity = true
                resetWatchdog()
                if (streamEvent.type === 'content_block_start' || streamEvent.type === 'content_block_delta') turnTimer.markFirstOutput()
                const nextStreaming = reduceStreamChunk(targetStreaming, streamEvent)
                if (nextStreaming) {
                  targetStreaming = nextStreaming
                  presenter.update(targetStreaming)
                }
              },
              (titleEvent) => {
                if (titleEvent.session_id === sessionId && titleEvent.title) {
                  if (!titleEvent.provisional) receivedGeneratedTitle = true
                  store.updateSession(sessionId, { title: titleEvent.title })
                }
              },
              // The host's keepalive proves the connection lives while a tool runs or a permission waits: it holds the watchdog off,
              // without counting as activity of the turn (a dropped connection may still be retried).
              resetWatchdog,
              streamPath,
            )

        } catch (error) {
          streamError = error
        }

        if (streamError === null) break // clean exit

        const isAbort =
          isStopRequested(sessionId) ||
          (streamError instanceof DOMException && (streamError as DOMException).name === 'AbortError')

        if (isAbort || committed) throw streamError

        // TypeError = "Failed to fetch" / network drop — retryable, but only when the
        // backend never got the chance to start the turn (no chunk/runtime event was
        // observed yet). If it did, the backend has no idempotency key to tell a retry
        // apart from a brand-new turn, so resubmitting here could duplicate tool calls
        // that already ran (bash commands, file writes, external API calls). In that
        // case we fall through to surfacing a connection error instead, preserving
        // whatever partial content already streamed.
        //
        // Two ways a network drop surfaces here: `instanceof TypeError` (a failed fetch, as in any web app), or an explicit
        // `.retryable` tag the host puts on an error event of the stream — see makeRetryableError.
        const isRetryableNetworkDrop =
          streamError instanceof TypeError || (streamError as RetryableError | undefined)?.retryable === true
        if (retryAttempt < MAX_RETRIES && isRetryableNetworkDrop && !receivedServerActivity) {
          retryAttempt++
          const delay = RETRY_BASE_MS * (2 ** (retryAttempt - 1)) // 1s, 2s, 4s
          store.updateMessage(sessionId, assistantMessageId, (msg) => ({
            ...msg,
            content: [{ type: 'text' as const, text: t('chat.streaming.useChatStream.reconnecting', { attempt: retryAttempt, max: MAX_RETRIES }) }],
          }))
          await new Promise<void>((resolve) => setTimeout(resolve, delay))
          if (isStopRequested(sessionId)) break
          store.clearStreaming(sessionId)
          targetStreaming = []
          presenter.flush(targetStreaming)
          continue
        }

        throw streamError
      }

      if (!committed) {
        await presenter.drain()
        flushSync()
        const content = streamingToContentBlocks(useSessionStore.getState().getStreaming(sessionId))
        store.updateMessage(sessionId, assistantMessageId, (message) => ({
          ...message,
          content: content.length > 0 ? content : [{ type: 'text', text: t('chat.streaming.useChatStream.emptyResponse') }],
        }))
        store.clearStreaming(sessionId)
      }
    } catch (error) {
      if (committed) return
      // The backend could not take the last turn back (it starts inside what a compaction kept, or it does not hold this
      // prompt): put the conversation back as it was and send the prompt as a new turn instead of failing.
      if (regeneratedFrom && error instanceof Error && error.message.includes(CANNOT_ASK_AGAIN)) {
        store.updateSession(sessionId, { messages: messagesBefore })
        store.clearStreaming(sessionId)
        fallBackToNewTurn = true
        return
      }
      // A watchdog-triggered abort looks identical to a user Stop at the
      // AbortError level, but it isn't one - the turn stalled, not the user's
      // choice, so unlike a real Stop it must surface as a visible failure
      // (including marking the user's own message as failed to send).
      if (!watchdogTimedOut && (isStopRequested(sessionId) || (error instanceof DOMException && error.name === 'AbortError'))) {
        flushPresenter()
        const partial = streamingToContentBlocks(useSessionStore.getState().getStreaming(sessionId))
        store.updateMessage(sessionId, assistantMessageId, (message) => ({
          ...message,
          content: partial,
        }))
        store.clearStreaming(sessionId)
        return
      }
      const errorKind = watchdogTimedOut ? 'timeout' : (error as RetryableError | undefined)?.errorKind
      const errMsg = watchdogTimedOut
        ? 'No response from the agent. The connection may have stalled.'
        : error instanceof Error ? error.message : 'Unable to reach the backend.'
      flushPresenter()
      const partial = streamingToContentBlocks(useSessionStore.getState().getStreaming(sessionId))
      const content = [...partial, { type: 'text' as const, text: errorMarkdown(errMsg, errorKind, t) }]
      store.updateMessage(sessionId, assistantMessageId, (message) => ({ ...message, content }))
      store.updateMessage(sessionId, userMessageId, (message) => ({ ...message, status: 'error' }))
      store.clearStreaming(sessionId)
      announceAgentFailed(sessionId, errMsg)
    } finally {
      if (watchdogTimer !== null) clearTimeout(watchdogTimer)
      if (syncTimerRef.current !== null) {
        clearTimeout(syncTimerRef.current)
        syncTimerRef.current = null
      }
      presenter.cancel()
      clearSharedController(sessionId)
      clearStopRequested(sessionId)
      store.setIsStreaming(sessionId, false)
      store.updateAgentState(sessionId, { isThinking: false, activeTool: null, pendingPermission: null, stage: null, authorizations: [] })
      // Only the first turn triggers server-side title generation at all
      // (see the engine's TotalTurns==1 check) - and only once it actually
      // completed (committed), since an aborted/failed turn never reaches
      // that point server-side either.
      if (committed && isFirstMessage) {
        void pollForGeneratedTitle(sessionId, () => receivedGeneratedTitle)
      }
      if (fallBackToNewTurn) void sendMessageRef.current?.(text, { ...opts, regenerate: false })
    }
  }, [sessionId])
  sendMessageRef.current = sendMessage

  const stopMessage = useCallback(async () => {
    const store = useSessionStore.getState()
    if (!sessionId || !store.isSessionStreaming(sessionId)) return

    // markStopRequested/abortSharedController operate on the shared registry
    // (see chatControllers.ts), not a ref local to this hook instance — the
    // turn may have been started by a different useChat(sessionId) caller
    // (e.g. PlanEditorPanel's own hook after "Proceed"), and this needs to
    // reach that instance's in-flight fetch/EventSource, not just this one's.
    markStopRequested(sessionId)
    try {
      await api.post(`/sessions/${sessionId}/interrupt`)
    } catch {
      // Best effort — local abort below still stops the UI stream immediately.
    } finally {
      abortSharedController(sessionId)
    }
  }, [sessionId])

  return { isStreaming, sendMessage, stopMessage }
}

function openKnowledgePanel(sessionId: string, ragResults?: RAGSearchResult[]) {
  if (!ragResults || ragResults.length === 0) return
  useUIStore.getState().openRightPanel({
    kind: 'knowledge',
    fromAgent: true,
    title: 'Knowledge Context',
    sessionId,
    sourceLabel: `${ragResults.length} retrieved excerpt${ragResults.length > 1 ? 's' : ''}`,
    knowledgeResults: ragResults,
  })
}

function syncAssistantPlaceholder(
  sessionId: string,
  assistantMessageId: string,
  store: ReturnType<typeof useSessionStore.getState>,
) {
  const content = streamingToContentBlocks(store.getStreaming(sessionId))
  store.updateMessage(sessionId, assistantMessageId, (message) => ({
    ...message,
    content,
  }))
}
