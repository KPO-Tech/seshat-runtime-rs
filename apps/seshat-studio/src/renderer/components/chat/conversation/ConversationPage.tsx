import { useCallback, useEffect, useMemo, useState } from 'react'
import { RunsPanel } from '../workflow/RunsPanel'
import { ConversationFolderNotice } from '@renderer/components/sandbox/SandboxFolderNotice'
import { api } from '@renderer/api/client'
import type { PlanDocument } from '@renderer/api/types'
import { useSessionRuns, useWorkflowRuns, type RunDecision, type WorkflowRun } from '@renderer/stores/workflowRuns'
import { useParams } from 'react-router'
import { useSessionStore, DEFAULT_AGENT_STATE, type ChatAttachment } from '@renderer/stores/session'
import { useStreamingTools } from '@renderer/components/chat/state/useStreamingTools'
import { useUIStore } from '@renderer/stores/ui'
import { isRenderableMessage } from '../messages/MessageItem'
import { withArchivedHistory } from '@renderer/lib/compactedHistory'
import { ConversationComposer } from '../composer/ConversationComposer'
import { useDraftAttachments } from '../composer/useDraftAttachments'
import { useConversationModes } from './useConversationModes'
import { useConversationPanels } from './useConversationPanels'
import { ConversationPendingPanels } from './ConversationPendingPanels'
import { useConversationRuntimeActions } from './useConversationRuntimeActions'
import { useConversationSessionLoad } from './useConversationSessionLoad'
import { useConversationModels } from './useConversationModels'
import { ConversationEmpty } from './ConversationEmpty'
import { BackgroundNotice, FallbackNotice, StopNotice } from './StopNotice'
import { useBackgroundTurn } from './useBackgroundTurn'
import { notableStop } from './stopReason'
import { useLiveActivityForAgent } from '../messages/liveActivity'
import { MessageList } from '../messages/MessageList'
import { useToast, ToastStack } from '@renderer/components/ui/Toast'
import { useChat } from '@renderer/hooks/useChat'
import { RichActionProvider } from '../richblocks/view/actions/richActions'
import { filePlace } from '../richblocks/view/actions/filePlace'
import { useMergeWhenReady } from '../panels/changes/useMergeWhenReady'
import './ConversationPage.css'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'

/** The conversation of the route, or of the session given (a panel beside another page, like a workflow's agent). */
export function ConversationPage({ sessionId }: { sessionId?: string } = {}) {
  const { t } = useTranslation('chat')
  const params = useParams()
  const id = sessionId ?? params.id
  const updateSession = useSessionStore((s) => s.updateSession)
  // This conversation only: reading the whole list drew the page again whenever any conversation changed.
  const session = useSessionStore((s) => (id ? s.sessions.find((item) => item.id === id) : undefined))
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const filesOpen = useUIStore((s) =>
    s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'files' && p.sessionId === id))
  )
  const { toasts, show: showToast } = useToast()

  const {
    allModelChoices,
    selectedProviderId,
    selectedModelId,
    selectedModelChoice,
    selectedModelChoiceId,
    loadingModelProviderIds,
    modelLoadError,
    handleModelSelect,
    handleModelRetry,
  } = useConversationModels({
    sessionId: id,
    session,
    updateSession,
    onSaveError: () => showToast(t('chat.conversation.conversationPage.modelSaveFailed'), 'err'),
  })

  const {
    handleExecutionModeSelect,
    handleProjectChange,
  } = useConversationModes({
    sessionId: id,
    updateSession,
  })

  const agentState = useSessionStore((s) => (id ? s.agentStates[id] : null) ?? DEFAULT_AGENT_STATE)
  const pendingPermission = agentState.pendingPermission
  const pendingAuthorization = agentState.authorizations[0] ?? null
  // A turn that ended on a limit says so, with a way to carry on (it looked like a finished one).
  const stopped = notableStop(agentState.lastStopReason)
  const isPlanPending = pendingPermission?.toolName === 'exit_plan_mode'
  const pendingPlan = useSessionStore((s) => (id ? s.getPendingPlan(id) : undefined))
  // Only the tool calls of the stream: the page reads none of its text, and reading every block drew the whole page with each token.
  const streamingTools = useStreamingTools(id)
  const pendingAskUser = streamingTools.find((b) => b.name === 'ask_user_question' && b._prompt) ?? null
  const liveActivity = useLiveActivityForAgent(agentState)
  const [inputValue, setInputValue] = useState('')
  const [selectedCorpusId, setSelectedCorpusId] = useState<string | null>(null)
  const {
    attachments,
    uploadingAttachments,
    attachmentError,
    setAttachmentError,
    clearAttachments,
    handleAttachFiles,
    handleRemoveAttachment,
    hasUploadingAttachments,
    uploadedFileIds,
    sentAttachments,
  } = useDraftAttachments(id)
  // Brief "done" checkmark after a genuinely successful turn - fires only
  // from useChat's actual commit path (see onTurnSuccess below), never on
  // isStreaming's falling edge alone, since that also fires on failure and
  // would otherwise flash a success checkmark on an errored turn.
  const [justCompleted, setJustCompleted] = useState(false)
  const { sendMessage, stopMessage, isStreaming } = useChat(id || '', {
    onCompaction: (preTokens, postTokens) => {
      const saved = preTokens - postTokens
      showToast(t('chat.conversation.conversationPage.compacted', { saved: saved.toLocaleString(), before: preTokens.toLocaleString(), after: postTokens.toLocaleString() }), 'info')
    },
    onTurnSuccess: () => {
      setJustCompleted(true)
      setTimeout(() => setJustCompleted(false), 1500)
    },
  })

  // A turn the host runs that this page does not stream (the page left and came back): followed from the session.
  const backgroundTurn = useBackgroundTurn(id, isStreaming)

  useConversationPanels({
    sessionId: id,
    agentState,
    filesOpen,
    isPlanPending,
    pendingPlan,
    openRightPanel,
  })

  useMergeWhenReady(id || '', sendMessage, isStreaming)

  const askFromAnswer = useCallback((text: string) => void sendMessage(text), [sendMessage])
  // Stable, like every handler MessageList passes to the messages: a new function at each render drew them all again.
  const retryMessage = useCallback((text: string, attachments?: ChatAttachment[]) => {
    // Asked again for the last turn, the answer takes the place of the old one; an edited prompt is a new turn (see sendMessage).
    void sendMessage(text, { regenerate: true, ...(attachments?.length ? { fileIds: attachments.map((a) => a.id), attachments } : {}) })
  }, [sendMessage])
  const openFromAnswer = useCallback(
    (path: string) => {
      const place = filePlace(path, session?.projectPath)
      const showInFiles = () => openRightPanel({ kind: 'files', title: t('chat.conversation.conversationPage.files'), sessionId: id, focusPath: place.path })
      // openPath only reaches the app's own data folder: a file of a project is opened by its path, and the main process refuses a program.
      // What cannot be opened that way (a relative path with no project, a program) is shown in the Files panel instead of doing nothing.
      if (place.where === 'system') (native?.openLocalPath?.(place.path) ?? Promise.reject(new Error('no bridge'))).catch(showInFiles)
      else showInFiles()
    },
    [session?.projectPath, openRightPanel, id],
  )

  const { loading: sessionLoading } = useConversationSessionLoad({
    sessionId: id,
    session,
    updateSession,
    sendMessage,
    setInputValue,
  })

  // session can go away mid-render (e.g. deleting the currently-open
  // conversation re-renders this component before navigate('/') takes
  // effect) - every hook below must still run the same way regardless, so
  // the "session not found" return sits after all of them, not before.
  // Kept between renders while nothing it depends on changes: the archived messages are copied by withArchivedHistory, and new copies at
  // every render drew all of them again.
  const sessionMessages = session?.messages
  const archivedMessages = session?.archivedMessages
  const showsLiveAnswer = isStreaming && !pendingPermission && !pendingAskUser
  const visibleMessages = useMemo(() => {
    const all = sessionMessages ?? []
    const currentMessages = all.filter((message, index) => (
      isRenderableMessage(message) || (showsLiveAnswer && message.role === 'assistant' && index === all.length - 1)
    ))
    // A compacted session shows what the compaction removed from the model's context above a divider.
    return withArchivedHistory(archivedMessages, currentMessages, isRenderableMessage)
  }, [sessionMessages, archivedMessages, showsLiveAnswer])

  // The conversation's workflow runs (14.20e1): read when it opens, followed through their streams.
  const runs = useSessionRuns(id)
  const loadRuns = useWorkflowRuns((s) => s.load)
  const loadWorkflows = useWorkflowRuns((s) => s.loadWorkflows)
  useEffect(() => {
    if (!id) return
    void loadWorkflows()
    void loadRuns(id)
  }, [id, loadRuns, loadWorkflows])
  const waitingRun = runs.find((run) => run.state === 'waiting_plan')
  const runsPanelOpen = useWorkflowRuns((s) => (id ? Boolean(s.panelOpen[id]) : false))
  const continueRun = useCallback((run: WorkflowRun, decision: RunDecision, note: string) => {
    // The plan's card and panel read its status from the page's store: read it again once the host decided it.
    const planId = useSessionStore.getState().getPendingPlan(run.session)?.id
    void (async () => {
      const said = { approve: 'Approve the plan.', changes: note, push: 'Push the branch and open the pull request.', merge: 'Merge the pull request.' }[decision]
      await sendMessage(said, { runContinue: { runId: run.id, decision } })
      if (!planId) return
      try {
        useSessionStore.getState().upsertPlan(run.session, await api.get<PlanDocument>(`/plans/${planId}`))
      } catch {
        // the plan is read again when the conversation opens
      }
    })()
  }, [sendMessage])

  const {
    handlePlanProceed: proceedPlan,
    handlePlanDeny: denyPlan,
    onApproveTool,
    onDenyTool,
    onSubmitToolPrompt,
  } = useConversationRuntimeActions({
    sessionId: id,
    pendingPermission,
    sendMessage,
    onBlocked: (message) => showToast(message, 'err'),
  })

  // A run waiting at its plan decides it through the run, not through a message to the model.
  const handlePlanProceed = useCallback(async (planId: string) => {
    if (waitingRun) return continueRun(waitingRun, 'approve', '')
    return proceedPlan(planId)
  }, [waitingRun, continueRun, proceedPlan])
  const handlePlanDeny = useCallback(async (planId: string) => {
    if (waitingRun) return continueRun(waitingRun, 'changes', t('chat.workflow.planRejected'))
    return denyPlan(planId)
  }, [waitingRun, continueRun, denyPlan, t])

  if (!session) {
    // Every conversation open goes through this branch for however long
    // GET /sessions/:id takes, even a perfectly healthy one - without this,
    // "Conversation not found" flashed on every single open, not just a
    // genuinely missing session.
    if (sessionLoading) {
      return (
        <div className="conv-empty">
          <span className="size-5 animate-spin rounded-full border-2 border-[var(--border-strong)] border-t-[var(--accent-primary)]" />
        </div>
      )
    }
    return <ConversationEmpty />
  }

  return (
    <RichActionProvider ask={askFromAnswer} openFile={openFromAnswer} busy={isStreaming}>
    {/* The conversation's workflow runs open on its left (14.20e2), so the conversation stays free for the agent's words. */}
    <div className="flex min-h-0 min-w-0 flex-1">
    {runsPanelOpen && <RunsPanel sessionId={id!} />}
    <div className="conv-root">
      <ToastStack toasts={toasts} />

      <MessageList
        sessionId={id}
        messages={visibleMessages}
        blurred={isPlanPending}
        isStreaming={isStreaming}
        followEnd={backgroundTurn}
        pendingPermission={pendingPermission ?? pendingAuthorization}
        pendingAskUser={pendingAskUser}
        liveActivity={liveActivity}
        justCompleted={justCompleted}
        onApproveTool={onApproveTool}
        onDenyTool={onDenyTool}
        onSubmitToolPrompt={onSubmitToolPrompt}
        onRetryMessage={retryMessage}
      />


      <ConversationPendingPanels
        sessionId={id}
        pendingPlan={pendingPlan}
        pendingAskUser={pendingAskUser?.type === 'tool_use' ? pendingAskUser : null}
        pendingAuthorization={pendingAuthorization}
        onPlanProceed={handlePlanProceed}
        onPlanReject={handlePlanDeny}
        onSubmitToolPrompt={onSubmitToolPrompt}
      />


      {agentState.fellBackTo && <FallbackNotice model={agentState.fellBackTo} />}

      {backgroundTurn && <BackgroundNotice onStop={() => void api.post(`/sessions/${id}/interrupt`).catch(() => {})} />}

      {!isStreaming && !backgroundTurn && stopped && <StopNotice reason={stopped} onContinue={() => void sendMessage(t('chat.conversation.stopNotice.continueMessage'))} />}

      {session.projectPath && <ConversationFolderNotice projectPath={session.projectPath} refreshKey={isStreaming ? 'at work' : 'idle'} />}

      <ConversationComposer
        sessionId={id}
        inputValue={inputValue}
        setInputValue={setInputValue}
        selectedCorpusId={selectedCorpusId}
        setSelectedCorpusId={setSelectedCorpusId}
        projectPath={session.projectPath}
        onProjectChange={handleProjectChange}
        attachments={attachments}
        onAttachFiles={handleAttachFiles}
        onRemoveAttachment={handleRemoveAttachment}
        uploadingAttachments={uploadingAttachments}
        attachmentError={attachmentError}
        setAttachmentError={setAttachmentError}
        hasUploadingAttachments={hasUploadingAttachments}
        clearAttachments={clearAttachments}
        uploadedFileIds={uploadedFileIds}
        sentAttachments={sentAttachments}
        sendMessage={sendMessage}
        stopMessage={stopMessage}
        isStreaming={isStreaming}
        selectedProviderId={selectedProviderId}
        selectedModelId={selectedModelId}
        sessionModelLabel={session.modelLabel}
        selectedModelChoice={selectedModelChoice}
        selectedModelChoiceId={selectedModelChoiceId}
        allModelChoices={allModelChoices}
        loadingModelProviderIds={loadingModelProviderIds}
        modelLoadError={modelLoadError}
        handleModelSelect={handleModelSelect}
        handleModelRetry={handleModelRetry}
        executionMode={agentState.executionMode}
        onExecutionModeChange={handleExecutionModeSelect}
        onContinueRun={continueRun}
        onRunError={(message) => showToast(message, 'err')}
      />
    </div>
    </div>
    </RichActionProvider>
  )
}

