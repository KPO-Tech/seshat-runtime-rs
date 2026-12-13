import { ProviderIcon } from '@renderer/components/ui/ProviderIcon'
import { useWorkflowRuns, type RunDecision, type WorkflowRun } from '@renderer/stores/workflowRuns'
import { RunBar } from '../workflow/RunBar'
import { ChatInput } from './ChatInput'
import { ComposerStatusRow } from './ComposerStatusRow'
import type { ChatAttachment } from '@renderer/components/chat/attachments/attachmentTypes'
import type { ModelChoice } from '@renderer/components/chat/conversation/useConversationModels'
import { modelSelectorOptions } from '@renderer/components/chat/conversation/modelOptions'
import { modelAlias } from '@renderer/lib/modelAlias'
import { useTranslation } from 'react-i18next'

type SendMessageOptions = {
  corpusId?: string | null
  fileIds?: string[]
  attachments?: ChatAttachment[]
  agentSlug?: string
  providerSettingId?: string | null
  modelId?: string | null
}

type ConversationComposerProps = {
  sessionId?: string
  inputValue: string
  setInputValue: (value: string) => void
  selectedCorpusId: string | null
  setSelectedCorpusId: (id: string | null) => void
  projectPath?: string
  onProjectChange: (path: string) => void
  attachments: ChatAttachment[]
  onAttachFiles: (files: FileList) => void | Promise<void>
  onRemoveAttachment: (id: string) => void
  uploadingAttachments: boolean
  attachmentError: string | null
  setAttachmentError: (error: string | null) => void
  hasUploadingAttachments: boolean
  clearAttachments: () => void
  uploadedFileIds: string[]
  sentAttachments: ChatAttachment[]
  sendMessage: (prompt: string, options?: SendMessageOptions) => void | Promise<unknown>
  stopMessage: () => void | Promise<unknown>
  isStreaming: boolean
  selectedProviderId: string | null
  selectedModelId: string | null
  sessionModelLabel?: string
  selectedModelChoice: ModelChoice | null
  selectedModelChoiceId: string | null
  allModelChoices: ModelChoice[]
  loadingModelProviderIds: string[]
  modelLoadError: string | null
  handleModelSelect: (choiceId: string) => void
  handleModelRetry: () => void
  executionMode?: 'execute' | 'plan' | 'pair_programming'
  /** Goes on with the conversation's run waiting at its plan (14.20e2). */
  onContinueRun?: (run: WorkflowRun, decision: RunDecision, note: string) => void
  /** Told when the host refuses something the run bar asked (a stop), so it is said, not swallowed. */
  onRunError?: (message: string) => void
  onExecutionModeChange?: (mode: 'execute' | 'plan') => void
}

export function ConversationComposer({
  sessionId,
  inputValue,
  setInputValue,
  selectedCorpusId,
  setSelectedCorpusId,
  projectPath,
  onProjectChange,
  attachments,
  onAttachFiles,
  onRemoveAttachment,
  uploadingAttachments,
  attachmentError,
  setAttachmentError,
  hasUploadingAttachments,
  clearAttachments,
  uploadedFileIds,
  sentAttachments,
  sendMessage,
  stopMessage,
  isStreaming,
  selectedProviderId,
  selectedModelId,
  sessionModelLabel,
  selectedModelChoice,
  selectedModelChoiceId,
  allModelChoices,
  loadingModelProviderIds,
  modelLoadError,
  handleModelSelect,
  handleModelRetry,
  executionMode,
  onExecutionModeChange,
  onContinueRun,
  onRunError,
}: ConversationComposerProps) {
  const { t } = useTranslation('chat')
  return (
    <div className="conv-input-area">
      <div className="conv-input-inner">
        {/* The run going on, in one line above the composer (14.20e2). */}
        {sessionId && onContinueRun && <RunBar sessionId={sessionId} onContinue={onContinueRun} onError={onRunError} busy={isStreaming} />}
        <ChatInput
          value={inputValue}
          onChange={setInputValue}
          onSend={() => {
            if (hasUploadingAttachments) {
              setAttachmentError('Wait for attachments to finish uploading before sending.')
              return
            }
            const prompt = inputValue.trim() || (attachments.length > 0 ? 'Please analyze the attached file(s).' : '')
            if (!prompt) return
            setInputValue('')
            clearAttachments()
            // With a workflow chosen, the message starts a run of it (14.20e1); the choice is for this message only.
            const workflow = sessionId ? useWorkflowRuns.getState().chosen[sessionId] ?? undefined : undefined
            if (sessionId && workflow) useWorkflowRuns.getState().choose(sessionId, null)
            void sendMessage(prompt, {
              ...(workflow ? { workflow } : {}),
              corpusId: selectedCorpusId,
              fileIds: uploadedFileIds,
              attachments: sentAttachments,
              providerSettingId: selectedProviderId,
              modelId: selectedModelId,
            })
          }}
          onStop={() => { void stopMessage() }}
          placeholder={t('chat.composer.conversationComposer.messageSeshatos')}
          isStreaming={isStreaming}
          showInlineStatus={false}
          selectedCorpusId={selectedCorpusId}
          onCorpusChange={setSelectedCorpusId}
          projectPath={projectPath}
          onProjectChange={onProjectChange}
          attachments={attachments}
          onAttachFiles={onAttachFiles}
          onRemoveAttachment={onRemoveAttachment}
          isUploadingAttachments={uploadingAttachments}
          attachmentError={attachmentError}
          modelLabel={
            // A load failure on one provider must not blank out a model
            // that's actually selected and available from another provider
            // that succeeded - only claim "unavailable" when there's
            // genuinely nothing to choose from.
            allModelChoices.length === 0 && modelLoadError
              ? t('chat.composer.conversationComposer.modelsUnavailable')
              : modelAlias(selectedModelChoice?.model.display_name || selectedModelChoice?.model.model_id || sessionModelLabel || 'Model')
          }
          modelIcon={
            selectedModelChoice
              ? <ProviderIcon provider={selectedModelChoice.providerKind} size={13} />
              : undefined
          }
          modelOptions={allModelChoices.length > 0 ? modelSelectorOptions(allModelChoices) : undefined}
          selectedModelId={selectedModelChoiceId}
          onModelSelect={handleModelSelect}
          modelDisabled={loadingModelProviderIds.length > 0 && allModelChoices.length === 0}
          modelError={modelLoadError}
          onModelRetry={handleModelRetry}
          executionMode={executionMode}
          onExecutionModeChange={onExecutionModeChange}
        />
        {sessionId && <ComposerStatusRow sessionId={sessionId} projectPath={projectPath} />}
      </div>
    </div>
  )
}
