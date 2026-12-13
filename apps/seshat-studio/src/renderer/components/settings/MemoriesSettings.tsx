import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import type { UserPreferences } from '@renderer/api/types'
import { native } from '@renderer/native'
import { ActionButton, Notice, SelectField, SettingRow, SettingsCard, SettingsPage, StatusBadge, Toggle } from './kit'
import { Segmented } from './ThemeCards'
import { EmbeddingCard } from './EmbeddingCard'
import { MemoryCompare } from '@renderer/components/memory/MemoryCompare'
import { MemoryRow, memoryTypeLabel, type ListedMemory } from '@renderer/components/memory/MemoryRow'
import { useMemoryRequests } from '@renderer/stores/memoryRequests'
import { useProjectsStore } from '@renderer/stores/projects'

// The Memories page (14.8c4c, the manager since 14.18e2): learning and what happens to a memory to confirm, the
// memories to confirm, a memory written by hand, and the memories themselves, filtered by status and kind, each
// editable, with its history; and the export of them all.

const formTypes = ['preference', 'instruction', 'pattern', 'fact', 'context']

/** What happens to a memory that would replace one the person stated (14.18d2). */
type Conflicts = 'ask' | 'auto' | 'later'

/** The statuses the list can show; the active memories by default. */
const STATUSES = ['active', 'pending', 'superseded', 'retired', 'all'] as const
type StatusFilter = (typeof STATUSES)[number]

const emptyMemoryForm = {
  type: 'fact',
  key: '',
  value: '',
  source: 'manual',
  importance: 0.5,
  /** The project it goes to; empty for the person's own (14.18g2). */
  project: ''
}

/** The scope filter: the person's own memories, one project's (`project:<id>`), or all. */
const MINE = 'mine'
const ALL_SCOPES = 'all'

export function MemoriesSettings() {
  const { t } = useTranslation('settings')
  const [memories, setMemories] = useState<ListedMemory[]>([])
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [kind, setKind] = useState('all')
  const [whose, setWhose] = useState(ALL_SCOPES)
  const projects = useProjectsStore((state) => state.projects)
  const loadProjects = useProjectsStore((state) => state.load)
  const [status, setStatus] = useState<StatusFilter>('active')
  const [form, setForm] = useState(emptyMemoryForm)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [autoMemory, setAutoMemory] = useState(false)
  const [conflicts, setConflicts] = useState<Conflicts>('ask')
  const [autoMemoryBusy, setAutoMemoryBusy] = useState(true)
  const pending = useMemoryRequests((state) => state.pending)
  const loadPending = useMemoryRequests((state) => state.loadPending)

  useEffect(() => {
    let cancelled = false
    void loadPending()
    void loadProjects()
    api.get<UserPreferences>('/users/me/preferences')
      .then((prefs) => {
        if (cancelled) return
        setAutoMemory(prefs.memory_enabled === true)
        setConflicts(prefs.memory_conflicts ?? 'ask')
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setAutoMemoryBusy(false)
      })
    return () => {
      cancelled = true
    }
  }, [])

  async function saveMemoryPrefs(change: Partial<UserPreferences>) {
    if (autoMemoryBusy) return
    setAutoMemoryBusy(true)
    setError(null)
    try {
      // The save replaces the whole record, so send back what is stored with only this choice changed.
      const current = await api.get<UserPreferences>('/users/me/preferences')
      const saved = await api.put<UserPreferences>('/users/me/preferences', { ...current, ...change })
      setAutoMemory(saved.memory_enabled === true)
      setConflicts(saved.memory_conflicts ?? 'ask')
    } catch (err) {
      setError(err instanceof Error ? err.message : t('memories.errors.saveSetting'))
    } finally {
      setAutoMemoryBusy(false)
    }
  }

  const loadMemories = useCallback(async () => {
    try {
      const data = await api.get<{ memories: ListedMemory[]; count: number }>('/memories')
      setMemories(data.memories ?? [])
    } catch (err) {
      setError(err instanceof Error ? err.message : t('memories.errors.load'))
    } finally {
      setLoading(false)
    }
  }, [t])

  // Read again when a memory to confirm is settled: the old one or the new one changes status.
  useEffect(() => {
    void loadMemories()
  }, [pending.length, loadMemories])

  function changed() {
    setError(null)
    void loadMemories()
    void loadPending()
  }

  const projectName = (memory: ListedMemory) =>
    memory.scope?.kind === 'project' ? (projects.find((project) => project.id === memory.scope?.id)?.name ?? memory.scope.id) : undefined
  const ofWhose = memories.filter((memory) => {
    if (whose === ALL_SCOPES) return true
    if (whose === MINE) return (memory.scope?.kind ?? 'user') === 'user'
    return memory.scope?.kind === 'project' && `project:${memory.scope.id}` === whose
  })
  const ofStatus = status === 'all' ? ofWhose : ofWhose.filter((memory) => (memory.status ?? 'active') === status)
  const shown = kind === 'all' ? ofStatus : ofStatus.filter((memory) => memory.type === kind)
  const canSave = form.key.trim().length > 0 || form.value.trim().length > 0

  async function handleCreate() {
    if (!canSave || saving) return
    setSaving(true)
    setError(null)
    try {
      await api.post<ListedMemory>('/memories', form)
      setForm(emptyMemoryForm)
      await loadMemories()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('memories.errors.save'))
    } finally {
      setSaving(false)
    }
  }

  async function handleExport(format: 'md' | 'json') {
    setError(null)
    setNotice(null)
    try {
      const content = format === 'md'
        ? await api.getText('/memories/export?format=md')
        : JSON.stringify(await api.get('/memories/export?format=json'), null, 2)
      const name = `seshat-memories-${new Date().toISOString().slice(0, 10)}.${format}`
      if (!native) {
        setError(t('memories.manage.exportUnavailable'))
        return
      }
      const saved = await native.saveFile(name, content)
      if (!saved.canceled) setNotice(t('memories.manage.exported', { path: saved.filePath ?? name }))
    } catch (err) {
      setError(err instanceof Error ? err.message : t('memories.manage.exportFailed'))
    }
  }

  // The kind filter offers the form's types and every kind a memory has (the ones learned from chats too).
  const kinds = ['all', ...new Set([...formTypes, ...ofStatus.map((memory) => memory.type)])]
  const typeOptions = formTypes.map((type) => ({ value: type, label: memoryTypeLabel(type, t) }))
  const kindOptions = kinds.map((type) => ({ value: type, label: t('memories.filterOption', { type: memoryTypeLabel(type, t), count: type === 'all' ? ofStatus.length : ofStatus.filter((memory) => memory.type === type).length }) }))
  const statusOptions = STATUSES.map((value) => ({
    value,
    label: t('memories.filterOption', {
      type: t(`memories.manage.statusFilter.${value}`),
      count: value === 'all' ? ofWhose.length : ofWhose.filter((memory) => (memory.status ?? 'active') === value).length
    })
  }))

  const scopeOptions = [
    { value: ALL_SCOPES, label: t('memories.filterOption', { type: t('memories.scopes.all'), count: memories.length }) },
    { value: MINE, label: t('memories.filterOption', { type: t('memories.scopes.mine'), count: memories.filter((memory) => (memory.scope?.kind ?? 'user') === 'user').length }) },
    ...projects.map((project) => ({
      value: `project:${project.id}`,
      label: t('memories.filterOption', {
        type: project.name,
        count: memories.filter((memory) => memory.scope?.kind === 'project' && memory.scope.id === project.id).length
      })
    }))
  ]
  const whereOptions = [{ value: '', label: t('memories.scopes.mine') }, ...projects.map((project) => ({ value: project.id, label: project.name }))]

  return (
    <SettingsPage id="memories" badge={<StatusBadge tone={autoMemory ? 'ok' : 'muted'}>{autoMemory ? t('memories.learning') : t('memories.manualOnly')}</StatusBadge>}>
      {error && <Notice tone="error">{error}</Notice>}
      {notice && <Notice tone="ok">{notice}</Notice>}

      <SettingsCard>
        <SettingRow title={t('memories.learnTitle')} hint={t('memories.learnHint')}>
          <Toggle label={t('memories.learnTitle')} enabled={autoMemory} onChange={(enabled) => void saveMemoryPrefs({ memory_enabled: enabled })} />
        </SettingRow>
        {autoMemory && (
          <SettingRow title={t('memories.conflicts.title')} hint={t(`memories.conflicts.${conflicts}Hint`)}>
            <Segmented
              label={t('memories.conflicts.title')}
              value={conflicts}
              options={[
                { value: 'ask', label: t('memories.conflicts.ask') },
                { value: 'auto', label: t('memories.conflicts.auto') },
                { value: 'later', label: t('memories.conflicts.later') }
              ]}
              onChange={(mode) => void saveMemoryPrefs({ memory_conflicts: mode as Conflicts })}
            />
          </SettingRow>
        )}
        <SettingRow title={t('memories.manage.exportTitle')} hint={t('memories.manage.exportHint')}>
          <ActionButton type="button" onClick={() => void handleExport('md')} disabled={memories.length === 0}>
            {t('memories.manage.exportMarkdown')}
          </ActionButton>
          <ActionButton type="button" onClick={() => void handleExport('json')} disabled={memories.length === 0}>
            {t('memories.manage.exportJson')}
          </ActionButton>
        </SettingRow>
      </SettingsCard>

      <EmbeddingCard />

      {pending.length > 0 && (
        <SettingsCard title={t('memories.confirm.pendingCard', { count: pending.length })} padded>
          <div className="grid gap-4">
            {pending.map((change) => (
              <MemoryCompare key={change.new.id} change={change} />
            ))}
          </div>
        </SettingsCard>
      )}

      <SettingsCard title={t('memories.addCard')} padded>
        <div className="grid gap-3">
          <div className="flex items-center gap-3">
            <div className="w-[150px] shrink-0">
              <SelectField value={form.type} options={typeOptions} onChange={(value) => setForm((current) => ({ ...current, type: value }))} />
            </div>
            {projects.length > 0 && (
              <div className="w-[170px] shrink-0" title={t('memories.scopes.where')}>
                <SelectField value={form.project} options={whereOptions} onChange={(value) => setForm((current) => ({ ...current, project: value }))} />
              </div>
            )}
            <div className="min-w-0 flex-1">
              <input
                value={form.key}
                aria-label={t('memories.memoryAria')}
                onChange={(event) => setForm((current) => ({ ...current, key: event.target.value }))}
                onKeyDown={(event) => event.key === 'Enter' && void handleCreate()}
                placeholder={t('memories.memoryPlaceholder')}
                className="h-10 w-full rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[13px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-faint)] focus:border-[var(--accent-primary)]"
              />
            </div>
            <ActionButton type="button" tone="primary" onClick={() => void handleCreate()} disabled={!canSave || saving}>
              {saving ? t('memories.saving') : t('memories.add')}
            </ActionButton>
          </div>
          <input
            value={form.value}
            aria-label={t('memories.detailsAria')}
            onChange={(event) => setForm((current) => ({ ...current, value: event.target.value }))}
            placeholder={t('memories.detailsPlaceholder')}
            className="h-10 w-full rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[13px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-faint)] focus:border-[var(--accent-primary)]"
          />
        </div>
      </SettingsCard>

      <SettingsCard
        title={t('memories.yourMemories')}
        action={
          <div className="flex gap-2">
            {projects.length > 0 && (
              <div className="w-[170px]">
                <SelectField value={whose} options={scopeOptions} onChange={setWhose} />
              </div>
            )}
            <div className="w-[170px]">
              <SelectField value={status} options={statusOptions} onChange={(value) => setStatus(value as StatusFilter)} />
            </div>
            <div className="w-[170px]">
              <SelectField value={kind} options={kindOptions} onChange={setKind} />
            </div>
          </div>
        }
      >
        {!loading && shown.length === 0 && <SettingRow title={t('memories.none')} hint={t('memories.noneHint')} />}
        {shown.map((memory) => (
          <MemoryRow key={memory.id} memory={memory} projectName={projectName(memory)} onChanged={changed} onError={setError} />
        ))}
      </SettingsCard>
    </SettingsPage>
  )
}
