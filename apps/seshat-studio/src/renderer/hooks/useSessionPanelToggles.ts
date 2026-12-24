import { useCallback } from 'react'
import { buildRightPanelId, useUIStore, type RightPanelKind } from '@renderer/stores/ui'
import { useTranslation } from 'react-i18next'

function rightPanelId(kind: RightPanelKind, sessionId?: string): string {
  return buildRightPanelId({ kind, sessionId })
}

// Session-scoped panel toggles (Computer / Files / Browser / GitHub / Terminal), fully
// self-contained around useUIStore - usable from the titlebar (Shell), which
// only knows the active session id from the route, not the rest of a loaded
// conversation's local state.
export function useSessionPanelToggles(sessionId?: string) {
  const { t } = useTranslation('chat')
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const closeRightPanel = useUIStore((s) => s.closeRightPanel)
  const computerOpen = useUIStore((s) => s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'computer' && p.sessionId === sessionId)))
  const browserOpen = useUIStore((s) => s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'browser' && p.sessionId === sessionId)))
  // "Terminal" is the user's own shell (a real PTY). What the agent's bash tool prints is not behind this button: it
  // is the agent's live view of a tool, opened from the tool's row in the chat (see ToolLineItem).
  const terminalOpen = useUIStore((s) => s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'shell' && p.sessionId === sessionId)))

  const githubOpen = useUIStore((s) => s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'github' && p.sessionId === sessionId)))
  const toggleGitHub = useCallback(() => {
    if (githubOpen) closeRightPanel(rightPanelId('github', sessionId))
    else openRightPanel({ kind: 'github', title: 'GitHub', sessionId })
  }, [closeRightPanel, githubOpen, openRightPanel, sessionId])

  // The dashboard of an analysis; the panel finds the project from the conversation's folder.
  const dashboardOpen = useUIStore((s) => s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'analysisDashboard' && p.sessionId === sessionId)))
  const toggleDashboard = useCallback(() => {
    if (dashboardOpen) closeRightPanel(rightPanelId('analysisDashboard', sessionId))
    else openRightPanel({ kind: 'analysisDashboard', title: t('chat.analytics.dashboardName'), sessionId })
  }, [closeRightPanel, dashboardOpen, openRightPanel, sessionId, t])

  const filesOpen = useUIStore((s) => s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'files' && p.sessionId === sessionId)))
  const toggleFiles = useCallback(() => {
    if (filesOpen) closeRightPanel(rightPanelId('files', sessionId))
    else openRightPanel({ kind: 'files', title: t('hooks.useSessionPanelToggles.files'), sessionId })
  }, [closeRightPanel, filesOpen, openRightPanel, sessionId, t])

  const toggleComputer = useCallback(() => {
    if (computerOpen) closeRightPanel(rightPanelId('computer', sessionId))
    else openRightPanel({ kind: 'computer', title: t('hooks.useSessionPanelToggles.session'), sessionId })
  }, [closeRightPanel, computerOpen, openRightPanel, sessionId])

  const toggleBrowser = useCallback(() => {
    if (browserOpen) closeRightPanel(rightPanelId('browser', sessionId))
    else openRightPanel({ kind: 'browser', title: t('hooks.useSessionPanelToggles.browser'), sessionId })
  }, [browserOpen, closeRightPanel, openRightPanel, sessionId])

  const toggleTerminal = useCallback(() => {
    if (terminalOpen) closeRightPanel(rightPanelId('shell', sessionId))
    else openRightPanel({ kind: 'shell', title: t('hooks.useSessionPanelToggles.terminal'), sessionId })
  }, [terminalOpen, closeRightPanel, openRightPanel, sessionId])

  return { computerOpen, filesOpen, browserOpen, terminalOpen, githubOpen, dashboardOpen, toggleDashboard, toggleComputer, toggleFiles, toggleBrowser, toggleTerminal, toggleGitHub }
}
