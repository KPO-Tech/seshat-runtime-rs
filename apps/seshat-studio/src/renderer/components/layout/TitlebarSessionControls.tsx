import { useEffect, useRef, useState } from 'react'
import { ChartHistogram, Computer, FileText, Github, Globe, Shield, Terminal } from '@icon-park/react'
import { api } from '@renderer/api/client'
import { IconButton } from '@renderer/components/ui/IconButton'
import { SelectorMenu, type SelectorOption } from '@renderer/components/ui/SelectorPill'
import { useSessionPanelToggles } from '@renderer/hooks/useSessionPanelToggles'
import { useUIStore, type UIPermissionMode } from '@renderer/stores/ui'
import { useDialogsStore } from '@renderer/stores/dialogs'
import { useSessionStore } from '@renderer/stores/session'
import { isAnalysis } from '@renderer/lib/analyticsHome'
import { useTranslation } from 'react-i18next'

// "auto" (Smart) asks about what its rules cannot place; "bypass" (Autonomous) works without asking all the time but still asks, each
// time, about what cannot be taken back, rights, the system and the protected places; "full" asks about nothing but the removal of a
// home, a drive or a system folder, and can be chosen once it is turned on in the settings (until then it is listed and says so;
// choosing it opens that setting). What each guarantees is said in the settings, under Environment.

function permissionModeTitle(mode: UIPermissionMode, t: (key: string) => string): string {
  if (mode === 'onRequest') return 'Ask First'
  return t(mode === 'auto' ? 'layout.titlebarSessionControls.smart' : mode === 'full' ? 'layout.titlebarSessionControls.fullAccess' : 'layout.titlebarSessionControls.autonomous')
}

function permissionModeColor(mode: UIPermissionMode): 'green' | 'orange' | 'red' {
  if (mode === 'onRequest') return 'green'
  return mode === 'full' ? 'red' : 'orange'
}

// The active conversation's panel toggles (Computer / Files / Browser / GitHub / Terminal)
// plus the always-visible permission mode selector, both formerly in
// ChatTopBar's per-conversation top bar - relocated into the titlebar itself
// (next to Home/Back/Forward) so that row could go away entirely. Computer/
// Browser/Terminal only render once a conversation is open; permission mode
// is a global setting, so it's available from Home too.
//
// In the Ask view only the browser is offered: the cards of the session are already beside the conversation, its agent has no shell, and its
// permissions are not the person's to set.
export function TitlebarSessionControls({ conversationId, variant = 'chat' }: { conversationId: string | null; variant?: 'chat' | 'knowledge' }) {
  const { t } = useTranslation('shell')
  const permissionMode = useUIStore((s) => s.permissionMode)
  const setPermissionMode = useUIStore((s) => s.setPermissionMode)
  const fullAccessEnabled = useUIStore((s) => s.fullAccessEnabled)
  const setFullAccessEnabled = useUIStore((s) => s.setFullAccessEnabled)
  const { computerOpen, filesOpen, browserOpen, terminalOpen, githubOpen, toggleComputer, toggleFiles, toggleBrowser, toggleTerminal, toggleGitHub, dashboardOpen, toggleDashboard } =
    useSessionPanelToggles(conversationId ?? undefined)
  const analysis = useSessionStore((s) => s.sessions.some((session) => session.id === conversationId && isAnalysis(session) && !!session.projectPath))
  const { t: tChat } = useTranslation('chat')
  const [permissionOpen, setPermissionOpen] = useState(false)
  const rootRef = useRef<HTMLDivElement>(null)

  // Whether full access was turned on: read when the menu opens, so that a change made in the settings is seen.
  useEffect(() => {
    if (!permissionOpen && permissionMode !== 'full') return
    void api
      .get<{ full_access_enabled?: boolean }>('/users/me/preferences')
      .then((prefs) => setFullAccessEnabled(prefs.full_access_enabled === true))
      .catch(() => {})
  }, [permissionOpen, permissionMode, setFullAccessEnabled])

  const permissionOptions: SelectorOption[] = [
    { id: 'auto', label: t('layout.titlebarSessionControls.smart') },
    { id: 'bypass', label: t('layout.titlebarSessionControls.autonomous') },
    fullAccessEnabled
      ? { id: 'full', label: t('layout.titlebarSessionControls.fullAccess') }
      : { id: 'full', label: t('layout.titlebarSessionControls.fullAccessOff') },
  ]

  useEffect(() => {
    if (!permissionOpen) return
    function handlePointerDown(event: MouseEvent) {
      if (!rootRef.current?.contains(event.target as Node)) setPermissionOpen(false)
    }
    document.addEventListener('mousedown', handlePointerDown)
    return () => document.removeEventListener('mousedown', handlePointerDown)
  }, [permissionOpen])

  function selectPermissionMode(mode: UIPermissionMode) {
    setPermissionOpen(false)
    // Not turned on yet: the way to it is the setting, not a mode that would be refused.
    if (mode === 'full' && !fullAccessEnabled) {
      useDialogsStore.getState().openConfig('environment')
      return
    }
    setPermissionMode(mode)
    if (conversationId) void api.patch(`/sessions/${conversationId}`, { permission_mode: mode }).catch(() => {})
  }

  return (
    <div className="flex items-center gap-0.5" ref={rootRef}>
      {conversationId && (
        <>
          {variant === 'chat' && analysis && <IconButton icon={<ChartHistogram size={14} />} variant="ghost" size={26} title={tChat('chat.analytics.dashboardName')} active={dashboardOpen} onClick={toggleDashboard} />}
          {variant === 'chat' && <IconButton icon={<Computer size={14} />} variant="ghost" size={26} title={t('layout.titlebarSessionControls.session')} active={computerOpen} onClick={toggleComputer} />}
          {variant === 'chat' && <IconButton icon={<FileText size={14} />} variant="ghost" size={26} title={t('layout.titlebarSessionControls.files')} active={filesOpen} onClick={toggleFiles} />}
          <IconButton icon={<Globe size={14} />} variant="ghost" size={26} title={t('layout.titlebarSessionControls.browser')} active={browserOpen} onClick={toggleBrowser} />
          {variant === 'chat' && <IconButton icon={<Github size={14} />} variant="ghost" size={26} title={t('layout.titlebarSessionControls.github')} active={githubOpen} onClick={toggleGitHub} />}
          {variant === 'chat' && <IconButton icon={<Terminal size={14} />} variant="ghost" size={26} title={t('layout.titlebarSessionControls.terminal')} active={terminalOpen} onClick={toggleTerminal} />}
        </>
      )}
      {variant === 'chat' && (
      <div className="relative">
        <IconButton
          icon={<Shield size={14} />}
          variant="ghost"
          size={26}
          title={permissionModeTitle(permissionMode, t)}
          active
          activeColor={permissionModeColor(permissionMode)}
          onClick={() => setPermissionOpen((v) => !v)}
        />
        {permissionOpen && (
          <SelectorMenu
            // The button sits at the right end of the title bar: a menu growing to its
            // right opened past the window edge and was cut off.
            align="right"
            options={permissionOptions}
            selectedId={permissionMode}
            onSelect={(id) => selectPermissionMode(id as UIPermissionMode)}
          />
        )}
      </div>
      )}
    </div>
  )
}
