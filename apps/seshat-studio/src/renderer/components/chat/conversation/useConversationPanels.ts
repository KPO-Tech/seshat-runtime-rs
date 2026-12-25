import { useEffect, useRef } from 'react'
import type { PlanDocument } from '@renderer/api/types'
import type { AgentState } from '@renderer/stores/session'
import type { RightPanelPayload } from '@renderer/stores/ui'
import { isFileTool } from '@renderer/components/chat/tools/toolDisplay'
import { announcedLocalPages, htmlArtifactPanel, presentedPages } from '@renderer/lib/htmlArtifact'
import { openInAppBrowser } from '@renderer/lib/openInAppBrowser'
import { useTranslation } from 'react-i18next'
import { useStreamingTools } from '@renderer/components/chat/state/useStreamingTools'
import { native } from '@renderer/native'

/**
 * Whether a tool drives the browser the panel shows: the app's own browser tools, or those of its Playwright server,
 * which drives the panel's tabs. A browser server of the person's own has its own browser.
 */
export function drivesTheBrowser(toolName: string | undefined): boolean {
  return /^(mcp__playwright__)?browser_/.test(toolName ?? '')
}

/** The id of the first call of a turn that drives the browser, if it made one. */
export function firstBrowsing(blocks: readonly { type: string; id?: string; name?: string }[]): string | undefined {
  return blocks.find((block) => block.type === 'tool_use' && drivesTheBrowser(block.name))?.id
}

/**
 * Whether a turn has called a tool of the Playwright server, which alone drives the panel's tabs: the app's own browser
 * tools drive a browser of the host.
 */
export function drivesTheTabs(blocks: readonly { type: string; name?: string }[]): boolean {
  return blocks.some((block) => block.type === 'tool_use' && /^mcp__playwright__browser_/.test(block.name ?? ''))
}

type UseConversationPanelsArgs = {
  sessionId?: string
  agentState: AgentState
  filesOpen: boolean
  isPlanPending: boolean
  pendingPlan?: PlanDocument
  openRightPanel: (panel: RightPanelPayload) => void
}

export function useConversationPanels({
  sessionId,
  agentState,
  filesOpen,
  isPlanPending,
  pendingPlan,
  openRightPanel,
}: UseConversationPanelsArgs) {
  const { t } = useTranslation('chat')
  // Only the tool calls: the effects below follow tools, and reading every block drew the whole page again for each token.
  const streaming = useStreamingTools(sessionId)
  const browserToolNavigationRef = useRef<string | null>(null)
  const browsedRef = useRef<string | null>(null)
  const browsing = firstBrowsing(streaming)
  const drivingTabs = drivesTheTabs(streaming)
  const openedPagesRef = useRef(new Set<string>())
  // The plan the agent builds is the one thing the chat cannot show while it is written:
  // the first task opens the Session panel, once per session.
  const planOpenedRef = useRef<string | null>(null)
  const activeToolName = agentState.activeTool?.toolName
  const isFileToolActive = activeToolName != null && isFileTool(activeToolName)

  // A tab the agent opens goes to the conversation on screen, whether its panel is open or not.
  useEffect(() => {
    if (sessionId) void native?.browser?.follow(`session:${sessionId}`).catch(() => undefined)
  }, [sessionId])

  // While this conversation browses, the agent's tab is its own: said from the turn's first call that drives the panel's
  // tabs until the turn ends or the person leaves. Before the panel opens, which then finds the tab there.
  useEffect(() => {
    if (!sessionId || !drivingTabs) return undefined
    void native?.browser?.claim(`session:${sessionId}`).catch(() => undefined)
    return () => {
      void native?.browser?.claim(null).catch(() => undefined)
    }
  }, [drivingTabs, sessionId])

  // Opens the Browser panel when the agent starts browsing, and only for that: a page loads and moves on its own, and
  // the panel shows it live, which a chat row cannot; every other tool draws its result in the conversation, and a panel
  // opened for it stole the place of what the person was reading. Once a turn: a panel the person closes stays closed
  // while the agent goes on browsing.
  useEffect(() => {
    if (!sessionId || !browsing || browsedRef.current === browsing) return
    browsedRef.current = browsing
    openRightPanel({ kind: 'browser', title: 'Browser', sessionId, fromAgent: true })
  }, [browsing, sessionId, openRightPanel])

  useEffect(() => {
    if (!sessionId || planOpenedRef.current === sessionId) return
    const creating = streaming.some((block) => block.type === 'tool_use' && block.name === 'task_create')
    if (!creating) return
    planOpenedRef.current = sessionId
    openRightPanel({ kind: 'computer', title: t('chat.panels.computerPanel.session'), sessionId, fromAgent: true })
  }, [openRightPanel, sessionId, streaming, t])

  // Follows each read/write/edit call live while Files is showing: once each, so that a file the person opens meanwhile
  // stays.
  const followedRef = useRef<string | null>(null)
  useEffect(() => {
    if (!sessionId || !filesOpen || !isFileToolActive || !activeToolName) return
    const toolBlock = [...streaming].reverse().find((block) => block.type === 'tool_use' && block.name === activeToolName)
    if (toolBlock?.type !== 'tool_use' || followedRef.current === toolBlock.id) return
    followedRef.current = toolBlock.id
    openRightPanel({ kind: 'files', title: t('chat.conversation.useConversationPanels.files'), sessionId, focusToolId: toolBlock.id })
  }, [activeToolName, isFileToolActive, filesOpen, openRightPanel, sessionId, streaming])

  useEffect(() => {
    const tool = agentState.activeTool
    if (!tool?.toolName.startsWith('browser_')) return
    if (tool.toolName !== 'browser_open' && tool.toolName !== 'browser_navigate') return
    const toolBlock = [...streaming].reverse().find((block) => (
      block.type === 'tool_use' &&
      block.name === tool.toolName
    ))
    const input = toolBlock?.type === 'tool_use'
      ? toolBlock.input as Record<string, unknown> | undefined
      : undefined
    const target = typeof input?.url === 'string'
      ? input.url
      : typeof input?.target === 'string'
        ? input.target
        : null
    const navKey = target ? `${tool.toolName}:${target}` : null
    if (target && browserToolNavigationRef.current !== navKey) {
      browserToolNavigationRef.current = navKey
      void native?.browser?.openUrl(target, 'builtin', sessionId).catch(() => undefined)
    }
  }, [agentState.activeTool, sessionId, streaming])

  // A page a skill's command announced for the person to answer in (PPT Master's design confirmation) opens in the app's browser, once per
  // call and only for the turn being streamed: the agent waits for the answer there, and nothing else would show the person where.
  useEffect(() => {
    if (!sessionId) return
    const fresh = announcedLocalPages(streaming).filter((item) => !openedPagesRef.current.has(item.toolId))
    const page = fresh.at(-1)
    if (!page) return
    for (const item of fresh) openedPagesRef.current.add(item.toolId)
    openInAppBrowser(page.url, sessionId)
  }, [sessionId, streaming])

  // A web page the agent presents (present_artifact) opens live in the Artifact panel the moment the call finishes, once per call: only
  // calls of the turn being streamed, so reopening a conversation does not reopen the pages it showed.
  useEffect(() => {
    if (!sessionId) return
    const fresh = presentedPages(streaming).filter((item) => !openedPagesRef.current.has(item.toolId))
    const page = fresh.at(-1)
    if (!page) return
    for (const item of fresh) openedPagesRef.current.add(item.toolId)
    openRightPanel({ ...htmlArtifactPanel(sessionId, page.path, page.title), fromAgent: true })
  }, [openRightPanel, sessionId, streaming])

  // Auto-open the plan review panel when the agent calls exit_plan_mode
  // without a structured PlanDocument.
  useEffect(() => {
    if (!sessionId || !isPlanPending || pendingPlan) return
    openRightPanel({ kind: 'plan', title: t('chat.conversation.useConversationPanels.implementationPlan'), sessionId })
  }, [isPlanPending, openRightPanel, pendingPlan, sessionId])

  // Same auto-open for the structured/document-backed path - keyed on the
  // plan's own id so a brand new plan (a fresh submit_plan call, or a
  // revision after feedback) re-surfaces the panel even if it was closed or
  // showing something else, matching the raw-plan behavior above.
  useEffect(() => {
    if (!sessionId || !pendingPlan) return
    openRightPanel({ kind: 'plan', title: t('chat.conversation.useConversationPanels.implementationPlan'), sessionId, planId: pendingPlan.id })
  }, [openRightPanel, pendingPlan?.id, sessionId])
}
