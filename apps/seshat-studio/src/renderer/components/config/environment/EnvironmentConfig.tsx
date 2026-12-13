import { useEffect, useMemo, useState } from 'react'
import { ActionButton, Notice, SelectField, SettingRow, SettingsCard, SettingsPage, StatusBadge } from '../../settings/kit'
import { ConfinementCard } from './ConfinementCard'
import { EnvVarRow } from './EnvVarRow'
import type { EnvVarDef } from './environmentTypes'
import { groupEnvVars } from './environmentUtils'
import { AllowedPlaces } from './AllowedPlaces'
import { FullAccess } from './FullAccess'
import { MarkedFolders } from './MarkedFolders'
import { ProtectedFolders } from './ProtectedFolders'
import { fetchSandboxConfig, invalidateSandboxModeCache, saveProtectedPaths, saveSandboxMode, type SandboxMode } from './sandboxApi'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'

const SANDBOX_OPTIONS = [
  { value: 'local', label: 'config:environment.environmentConfig.directThisComputer' },
  { value: 'project', label: 'config:environment.environmentConfig.sandboxThisComputer' }
]

/** How often, and how many times, the page looks again while marks are being taken back. */
const LOOK_AGAIN_MS = 2000
const LOOKS = 30

const SANDBOX_HINTS: Record<SandboxMode, string> = {
  local: 'config:environment.environmentConfig.hintLocal',
  project: 'config:environment.environmentConfig.hintProject'
}

/** Where the agent's commands run, what confines them, and the secrets the backend reads at startup. */
export function EnvironmentConfig() {
  const { t } = useTranslation('config')
  const [catalog, setCatalog] = useState<EnvVarDef[]>([])
  const [status, setStatus] = useState<Record<string, boolean>>({})
  const [loading, setLoading] = useState(true)
  const [restarting, setRestarting] = useState(false)
  const [notice, setNotice] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null)
  const [sandboxMode, setSandboxMode] = useState<SandboxMode>('local')
  const [projectAvailable, setProjectAvailable] = useState(false)
  const [projectReason, setProjectReason] = useState('')
  const [protectedPaths, setProtectedPaths] = useState<string[]>([])
  const [marked, setMarked] = useState<string[]>([])
  const [looks, setLooks] = useState(0)
  const [applying, setApplying] = useState(false)
  const [directConfined, setDirectConfined] = useState(false)
  const [dockerRemoved, setDockerRemoved] = useState(false)

  async function load() {
    setLoading(true)
    setNotice(null)
    try {
      const [nextCatalog, nextStatus, sandbox] = await Promise.all([
        native?.envVars?.catalog() ?? Promise.resolve([]),
        native?.envVars?.status() ?? Promise.resolve({}),
        fetchSandboxConfig()
      ])
      setCatalog(nextCatalog)
      setStatus(nextStatus)
      if (sandbox) {
        setSandboxMode(sandbox.mode)
        setProjectAvailable(sandbox.project_available === true)
        setProjectReason(sandbox.project_unavailable_reason ?? '')
        setProtectedPaths(sandbox.deny_read ?? [])
        setMarked(sandbox.marked ?? [])
        setDirectConfined(sandbox.direct_confined === true)
        setDockerRemoved(sandbox.docker_mode_removed === true)
      }
    } catch (err) {
      setNotice({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to load environment variables.' })
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void load()
  }, [])

  // Switched off, the marks are taken back behind the answer: the list is read again until it is empty.
  useEffect(() => {
    if (sandboxMode !== 'local' || marked.length === 0 || looks >= LOOKS) return
    const timer = setTimeout(() => {
      void fetchSandboxConfig().then((sandbox) => {
        if (sandbox) setMarked(sandbox.marked ?? [])
        setLooks((count) => count + 1)
      })
    }, LOOK_AGAIN_MS)
    return () => clearTimeout(timer)
  }, [sandboxMode, marked, looks])

  async function changeSandboxMode(mode: string) {
    const next: SandboxMode = mode === 'project' ? 'project' : 'local'
    const previous = sandboxMode
    setSandboxMode(next)
    setApplying(true)
    setNotice(null)
    try {
      const saved = await saveSandboxMode(next)
      setMarked(saved.marked ?? [])
      setLooks(0)
      setDirectConfined(saved.direct_confined === true)
      invalidateSandboxModeCache()
      setDockerRemoved(false)
    } catch (err) {
      setSandboxMode(previous)
      setNotice({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to save the sandbox setting.' })
    } finally {
      setApplying(false)
    }
  }

  async function changeProtectedPaths(next: string[]) {
    setApplying(true)
    setNotice(null)
    try {
      const saved = await saveProtectedPaths(next)
      setProtectedPaths(saved.deny_read ?? next)
    } catch (err) {
      setNotice({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to change what is protected.' })
    } finally {
      setApplying(false)
    }
  }

  const sandboxOptions = SANDBOX_OPTIONS.filter((option) => option.value !== 'project' || projectAvailable || sandboxMode === 'project').map((option) => ({ ...option, label: t(option.label) }))

  const groups = useMemo(() => groupEnvVars(catalog), [catalog])

  async function refreshStatus() {
    setStatus(await (native?.envVars?.status() ?? Promise.resolve({})))
  }

  async function applyRestart() {
    setRestarting(true)
    setNotice(null)
    try {
      const result = await native?.envVars?.restartBackend()
      setNotice(result?.ok ? { tone: 'ok', text: t('environment.environmentConfig.backendRestartedTheChangesAre') } : { tone: 'error', text: result?.error ?? 'Backend restart is not available.' })
    } catch (err) {
      setNotice({ tone: 'error', text: err instanceof Error ? err.message : 'Backend restart failed.' })
    } finally {
      setRestarting(false)
    }
  }

  return (
    <SettingsPage
      id="environment"
      badge={<StatusBadge tone={sandboxMode === 'local' ? 'warn' : 'ok'}>{sandboxMode === 'local' ? t('environment.environmentConfig.direct') : t('environment.environmentConfig.sandbox')}</StatusBadge>}
      actions={
        <ActionButton type="button" onClick={() => void applyRestart()} disabled={restarting}>
          {restarting ? t('environment.environmentConfig.restarting') : t('environment.environmentConfig.restartBackend')}
        </ActionButton>
      }
    >
      {notice && <Notice tone={notice.tone}>{notice.text}</Notice>}
      {dockerRemoved && (
        <Notice tone="error">{t('environment.environmentConfig.theDockerModeYouHad')}</Notice>
      )}

      <FullAccess />

      <SettingsCard title={t('environment.environmentConfig.commands')}>
        <SettingRow
          title={t('environment.environmentConfig.whereCommandsRun')}
          hint={applying ? t('environment.environmentConfig.applyingThisCanTakeA') : (sandboxMode === 'project' && !projectAvailable && projectReason) || t(SANDBOX_HINTS[sandboxMode])}
        >
          <div className="w-[210px]">
            <SelectField value={sandboxMode} options={sandboxOptions} onChange={(value) => void changeSandboxMode(value)} />
          </div>
        </SettingRow>
      </SettingsCard>

      <ConfinementCard mode={sandboxMode} directConfined={directConfined} />

      {sandboxMode === 'project' && <ProtectedFolders paths={protectedPaths} busy={applying} onChange={(next) => void changeProtectedPaths(next)} />}

      <MarkedFolders paths={marked} on={sandboxMode === 'project'} />

      <AllowedPlaces />

      {!loading &&
        groups.map((group) => (
          <SettingsCard key={group.id} title={group.label}>
            {group.defs.map((def) => (
              <EnvVarRow key={def.key} def={def} configured={status[def.key] ?? false} onChanged={refreshStatus} />
            ))}
          </SettingsCard>
        ))}
    </SettingsPage>
  )
}
