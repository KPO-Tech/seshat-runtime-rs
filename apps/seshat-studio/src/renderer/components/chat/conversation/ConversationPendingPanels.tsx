import type { PlanDocument, ToolUseBlock } from '@renderer/api/types'
import { AskUserPanel } from '@renderer/components/chat/panels/AskUserPanel'
import { PlanArtifactCard } from '@renderer/components/chat/messages/PlanArtifactCard'
import { MemoryRequestPanel } from '@renderer/components/chat/panels/MemoryRequestPanel'
import { AuthorizationCard } from '@renderer/components/chat/panels/AuthorizationCard'
import type { PendingAuthorization } from '@renderer/lib/authorization'

type ConversationPendingPanelsProps = {
  sessionId?: string
  pendingPlan?: PlanDocument
  pendingAskUser: ToolUseBlock | null
  /** The permission shown: the oldest that waits. */
  pendingAuthorization: PendingAuthorization | null
  onPlanProceed: (planId: string) => void | Promise<void>
  onPlanReject: (planId: string) => void | Promise<void>
  onSubmitToolPrompt: (promptId: string, value: unknown) => void
}

export function ConversationPendingPanels({
  sessionId,
  pendingPlan,
  pendingAskUser,
  pendingAuthorization,
  onPlanProceed,
  onPlanReject,
  onSubmitToolPrompt,
}: ConversationPendingPanelsProps) {
  return (
    <>
      {sessionId && pendingPlan && (
        <div style={{ padding: '0 16px 8px', display: 'flex', justifyContent: 'center' }}>
          <PlanArtifactCard plan={pendingPlan} sessionId={sessionId} onProceed={onPlanProceed} onReject={onPlanReject} />
        </div>
      )}

      {pendingAuthorization && (
        <AuthorizationCard key={pendingAuthorization.promptId} asked={pendingAuthorization} onAnswer={onSubmitToolPrompt} />
      )}

      {pendingAskUser && pendingAskUser._prompt && (
        <AskUserPanel tool={pendingAskUser} onSubmitPrompt={onSubmitToolPrompt} />
      )}

      {sessionId && <MemoryRequestPanel sessionId={sessionId} />}
    </>
  )
}
