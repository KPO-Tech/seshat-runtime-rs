import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { PageTitle } from '@renderer/components/ui/PageTitle'
import { useNavigate } from 'react-router'
import { ApplicationOne, Down, Plus, Right, Scan, Search, SortThree } from '@icon-park/react'
import { Dropdown, type DropdownItem } from '@renderer/components/ui/Dropdown'
import { copyItem, openItem } from '@renderer/components/ui/menuItems'
import { ToastStack, useToast } from '@renderer/components/ui/Toast'
import { TASK_FINISHED_EVENT } from '@renderer/hooks/useTaskSync'
import { openInAppBrowser } from '@renderer/lib/openInAppBrowser'
import { finishedMessage } from '@renderer/lib/taskView'
import { cancelTask, isTaskActive, type TaskInfo } from '@renderer/lib/tasks'
import { nudgeTasks, useTasksStore } from '@renderer/stores/tasks'
import { useDialogsStore } from '@renderer/stores/dialogs'
import { AgentsConfig, type AgentSource } from './agents/AgentsConfig'
import { AvailableSkillCard, SkillCard } from './SkillCard'
import { ImportSkillsDialog } from './ImportSkillsDialog'
import { repoLogo } from './skillLogos'
import { SkillIconPicker } from './SkillIconPicker'
import { SKILLS_CHANGED_EVENT } from './SkillReviewHost'
import { categoryLabel, categoryOf, tagsFor } from './skillIcons'
import { deleteSkill, installSkillRepo, setSkillEnabled } from './skillsApi'
import type { CatalogEntry, Skill } from './skillsTypes'
import { useSkillCatalog } from './useSkillCatalog'
import { useSkillIcons } from './useSkillIcons'
import { filterSkills, useSkills } from './useSkills'
import { useGridColumns } from './useGridColumns'
import { useTranslation } from 'react-i18next'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'

type Tab = 'all' | 'builtin' | 'installed' | 'available' | 'agents'
type Sort = 'name' | 'status'

// The default view shows this many rows of each of the installed and built-in sections; the rest is behind "See all".
const PREVIEW_ROWS = 2
const AGENT_SOURCE_LABEL: Record<AgentSource, string> = { all: 'skills:skills.skillsPage.allCategories', 'built-in': 'skills:skills.skillsPage.sourceBuiltIn', organization: 'skills:skills.skillsPage.sourceOrganization', custom: 'skills:skills.skillsPage.sourceCustom' }
const GRID = 'grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3'

const matches = (entry: CatalogEntry, query: string) => `${entry.name} ${entry.description}`.toLowerCase().includes(query.trim().toLowerCase())

function Count({ value, active }: { value: number; active?: boolean }) {
  return <span className={`rounded-full px-1.5 py-0.5 text-[11px] leading-none ${active ? 'bg-[var(--surface-muted)] text-[var(--text-primary)]' : 'bg-[var(--surface-muted)] text-[var(--text-muted)]'}`}>{value}</span>
}

function Section({ title, count, action, children }: { title: string; count: number; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="mt-6 first:mt-4">
      <div className="mb-3 flex items-center justify-between">
        <h2 className="m-0 flex items-center gap-2 text-[16px] font-semibold text-[var(--text-primary)]">
          {title}
          <Count value={count} />
        </h2>
        {action}
      </div>
      {children}
    </section>
  )
}

function Pick({ label, value, items }: { label: string; value: string; items: DropdownItem[] }) {
  return (
    <Dropdown
      label={label}
      items={items}
      trigger={({ toggle }) => (
        <button type="button" onClick={toggle} className="flex h-8 cursor-pointer items-center gap-2 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 text-[12.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
          {value}
          <Down theme="outline" size={12} />
        </button>
      )}
    />
  )
}

// What the agent knows how to do (skills) and who it can be (agents): two lists of the same kind, one page.
export function SkillsPage() {
  const { t } = useTranslation('skills')
  const { skills, problems, loading, error, reload } = useSkills()
  const { available, reload: reloadCatalog, sourceOf } = useSkillCatalog()
  const { iconOf, isChosen, choose } = useSkillIcons()
  const openConfig = useDialogsStore((state) => state.openConfig)
  const { toasts, show } = useToast()
  const navigate = useNavigate()

  const [tab, setTab] = useState<Tab>('all')
  // A whole number of rows at any width: the cards a row holds depend on the width of the page.
  const { ref: gridRef, columns } = useGridColumns()
  const preview = columns * PREVIEW_ROWS
  const [query, setQuery] = useState('')
  const [enabledOnly, setEnabledOnly] = useState(false)
  const [sort, setSort] = useState<Sort>('name')
  const [category, setCategory] = useState('all')
  const [agentSource, setAgentSource] = useState<AgentSource>('all')
  const [agentSources, setAgentSources] = useState<AgentSource[]>([])
  const [pickingFor, setPickingFor] = useState<{ name: string; description: string } | null>(null)
  const [installing, setInstalling] = useState<string | null>(null)
  const [importing, setImporting] = useState(false)

  const local = useMemo(() => {
    const listed = filterSkills(skills, { query, collection: 'all', enabledOnly })
    const byName = (a: Skill, b: Skill) => (a.display_name || a.name).localeCompare(b.display_name || b.name)
    return [...listed].sort(sort === 'status' ? (a, b) => Number(b.enabled) - Number(a.enabled) || byName(a, b) : byName)
  }, [skills, query, enabledOnly, sort])
  const builtIn = useMemo(() => local.filter((skill) => skill.source === 'bundled'), [local])
  const installed = useMemo(() => local.filter((skill) => skill.source !== 'bundled'), [local])
  const offered = useMemo(
    () => available.filter((entry) => matches(entry, query) && (category === 'all' || (entry.category ?? categoryOf(entry)) === category)).sort((a, b) => a.name.localeCompare(b.name)),
    [available, query, category]
  )
  const categories = useMemo(() => [...new Set(available.map((entry) => entry.category ?? categoryOf(entry)))].sort(), [available])

  async function toggle(skill: Skill) {
    try {
      await setSkillEnabled(skill.name, !skill.enabled)
      await reload()
    } catch (err) {
      show(err instanceof Error ? err.message : 'Could not update this skill.', 'err')
    }
  }

  async function remove(skill: Skill) {
    if (!(await confirmAction(t('skills.skillsPage.confirmDelete', { name: skill.display_name || skill.name })))) return
    try {
      await deleteSkill(skill.name)
      await reload()
    } catch (err) {
      show(err instanceof Error ? err.message : 'Could not delete this skill.', 'err')
    }
  }

  async function install(entry: CatalogEntry) {
    setInstalling(entry.name)
    try {
      // The download goes on in the background: the card shows how far it is, and the window of what the skills need opens when it ends.
      await installSkillRepo(entry.url)
      nudgeTasks()
    } catch (err) {
      show(err instanceof Error ? err.message : 'Could not install this skill.', 'err')
    } finally {
      setInstalling(null)
    }
  }

  const openSkill = (skill: Skill) => navigate(`/skills/${encodeURIComponent(skill.name)}`)

  // The installations that are going on, by repository: they continue when the page is left, so what is shown comes from the tasks.
  const tasks = useTasksStore((state) => state.tasks)
  const installTasks = useMemo(() => new Map(tasks.filter((task) => (task.kind === 'skill.install' || task.kind === 'skill.clone') && isTaskActive(task)).map((task) => [task.subject, task])), [tasks])

  // When one ends, the lists are read again and the page says how it went.
  useEffect(() => {
    function onFinished(event: Event) {
      const task = (event as CustomEvent<TaskInfo>).detail
      if (task.kind !== 'skill.install' && task.kind !== 'skill.clone') return
      void Promise.all([reload(), reloadCatalog()])
      // A download that went well is followed by the window of what the skills need, which says the rest.
      if (task.kind === 'skill.clone' && task.status === 'succeeded') return
      const message = finishedMessage(task)
      show(message.failed ? `${message.title}: ${message.body}` : message.title, message.failed ? 'err' : undefined)
    }
    const onChanged = () => void Promise.all([reload(), reloadCatalog()])
    window.addEventListener(TASK_FINISHED_EVENT, onFinished)
    window.addEventListener(SKILLS_CHANGED_EVENT, onChanged)
    return () => {
      window.removeEventListener(TASK_FINISHED_EVENT, onFinished)
      window.removeEventListener(SKILLS_CHANGED_EVENT, onChanged)
    }
  }, [reload, reloadCatalog, show])

  async function stopInstall(task: TaskInfo) {
    try {
      await cancelTask(task.id)
    } catch (err) {
      show(err instanceof Error ? err.message : 'Could not cancel this installation.', 'err')
    }
    nudgeTasks()
  }

  const changeIcon = (target: { name: string; description: string }): DropdownItem => ({ id: 'icon', label: t('skills.skillsPage.changeIcon'), onSelect: () => setPickingFor(target) })

  const installedCard = (skill: Skill) => (
    <SkillCard
      key={skill.name}
      skill={skill}
      icon={iconOf(skill)}
      logo={isChosen(skill.name) ? undefined : repoLogo(skill.collection)}
      tags={tagsFor(skill)}
      onOpen={() => openSkill(skill)}
      source={sourceOf(skill.collection)}
      moreItems={[
        changeIcon(skill),
        ...(sourceOf(skill.collection) ? [openItem('source', t('skills.skillsPage.openSource'), sourceOf(skill.collection) ?? '')] : []),
        copyItem('copy', t('skills.skillsPage.copyName'), skill.name, (message) => show(message)),
        ...(skill.source === 'userSettings' ? [{ id: 'delete', label: t('skills.skillsPage.delete'), danger: true, onSelect: () => void remove(skill) }] : [])
      ]}
      useItems={[
        { id: 'toggle', label: skill.enabled ? t('skills.skillsPage.turnOff') : t('skills.skillsPage.turnOn'), onSelect: () => void toggle(skill) },
        { id: 'details', label: t('skills.skillsPage.viewFiles'), onSelect: () => openSkill(skill) }
      ]}
    />
  )

  const availableCard = (entry: CatalogEntry) => (
    <AvailableSkillCard
      key={entry.url}
      name={entry.name}
      description={entry.description}
      icon={iconOf(entry)}
      logo={isChosen(entry.name) ? undefined : repoLogo(entry.name)}
      url={entry.url}
      category={entry.category}
      skillCount={entry.skill_count}
      needs={entry.needs ?? []}
      onViewSource={() => openInAppBrowser(entry.url)}
      busy={installing === entry.name}
      installTask={installTasks.get(entry.name)}
      onCancelInstall={installTasks.get(entry.name) ? () => void stopInstall(installTasks.get(entry.name) as TaskInfo) : undefined}
      moreItems={[
        { id: 'install', label: t('skills.skillsPage.install'), onSelect: () => void install(entry) },
        openItem('source', t('skills.skillsPage.openSource'), entry.url),
        changeIcon(entry),
        copyItem('copy', t('skills.skillsPage.copyRepoAddress'), entry.url, (message) => show(message))
      ]}
      onInstall={() => void install(entry)}
    />
  )

  const seeAll = (to: Tab) => (
    <button type="button" onClick={() => setTab(to)} className="flex cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-[12.5px] font-medium text-[var(--accent-text)] hover:underline">
      {t('skills.skillsPage.seeAll')}
      <Right theme="outline" size={13} />
    </button>
  )

  const categoryPick = (
    <Pick
      label={t('skills.skillsPage.category')}
      value={category === 'all' ? t('skills.skillsPage.allCategories') : categoryLabel(category, t)}
      items={[{ id: 'all', label: t('skills.skillsPage.allCategories'), checked: category === 'all', onSelect: () => setCategory('all') }, ...categories.map((name) => ({ id: name, label: categoryLabel(name, t), checked: category === name, onSelect: () => setCategory(name) }))]}
    />
  )

  const tabs: Array<{ id: Tab; label: string; count?: number }> = [
    { id: 'all', label: t('skills.skillsPage.allSkills'), count: skills.length + available.length },
    { id: 'builtin', label: t('skills.skillsPage.builtIn'), count: skills.filter((skill) => skill.source === 'bundled').length },
    { id: 'installed', label: t('skills.skillsPage.installed'), count: skills.filter((skill) => skill.source !== 'bundled').length },
    { id: 'available', label: t('skills.skillsPage.available'), count: available.length }
  ]

  const nothing = <div className="flex flex-1 items-center justify-center py-16 text-[13px] font-semibold text-[var(--text-muted)]">{skills.length + available.length === 0 ? t('skills.skillsPage.noSkillsYetAddA') : t('skills.skillsPage.noSkillsMatchYourFilters')}</div>

  function content() {
    if (tab === 'agents') return <AgentsConfig query={query} sort={sort} source={agentSource} enabledOnly={enabledOnly} onSources={setAgentSources} />
    if (loading) return <div className="flex flex-1 items-center justify-center py-16 text-[13px] font-semibold text-[var(--text-muted)]">{t('skills.skillsPage.loading')}</div>
    if (tab === 'builtin') return builtIn.length === 0 ? nothing : <div className={`${GRID} mt-4`}>{builtIn.map(installedCard)}</div>
    if (tab === 'installed') return installed.length === 0 ? nothing : <div className={`${GRID} mt-4`}>{installed.map(installedCard)}</div>
    if (tab === 'available') {
      return offered.length === 0 ? nothing : (
        <Section title={t('skills.skillsPage.availableSkills')} count={offered.length} action={categoryPick}>
          <div className={GRID}>{offered.map(availableCard)}</div>
        </Section>
      )
    }
    if (installed.length + builtIn.length + offered.length === 0) return nothing
    return (
      <div ref={gridRef}>
        {installed.length > 0 && (
          <Section title={t('skills.skillsPage.installedSkills')} count={installed.length} action={installed.length > preview ? seeAll('installed') : undefined}>
            <div className={GRID}>{installed.slice(0, preview).map(installedCard)}</div>
          </Section>
        )}
        {builtIn.length > 0 && (
          <Section title={t('skills.skillsPage.builtInSkills')} count={builtIn.length} action={builtIn.length > preview ? seeAll('builtin') : undefined}>
            <div className={GRID}>{builtIn.slice(0, preview).map(installedCard)}</div>
          </Section>
        )}
        {offered.length > 0 && (
          <Section title={t('skills.skillsPage.availableSkills')} count={offered.length} action={categoryPick}>
            <div className={GRID}>{offered.map(availableCard)}</div>
          </Section>
        )}
      </div>
    )
  }

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden px-8 pt-5">
      <div className="flex shrink-0 items-start justify-between gap-4">
        <div className="flex min-w-0 items-center gap-3.5">
          <span className="flex size-12 shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]">
            <ApplicationOne theme="filled" size={24} fill="currentColor" />
          </span>
          <div className="min-w-0">
            <PageTitle>{t('skills.skillsPage.skills')}</PageTitle>
            <p className="m-0 mt-0.5 text-[13px] text-[var(--text-muted)]">
              {t('skills.skillsPage.extendSeshatosWithSpecializedSkills')}
            </p>
          </div>
        </div>
        {(
          <div className="flex shrink-0 items-center gap-2">
            <button
              type="button"
              aria-pressed={enabledOnly}
              onClick={() => setEnabledOnly((value) => !value)}
              className={`h-9 cursor-pointer rounded-lg border px-3.5 text-[13px] font-semibold ${enabledOnly ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)] text-[var(--accent-text)]' : 'border-[var(--border-soft)] bg-[var(--surface-panel)] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]'}`}
            >
              {t('skills.skillsPage.mySkills')}
            </button>
            <button type="button" onClick={() => setImporting(true)} title={t('skills.skillsPage.useTheSkillsOfClaude')} className="flex h-9 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 text-[13px] font-semibold text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
              <Scan theme="outline" size={15} />
              {t('skills.skillsPage.scan')}
            </button>
            <button type="button" onClick={() => openConfig('skills')} className="flex h-9 cursor-pointer items-center gap-1.5 rounded-lg border-0 bg-[var(--accent-primary)] px-4 text-[13px] font-semibold text-app-on-primary hover:opacity-90">
              <Plus theme="outline" size={15} />
              {t('skills.skillsPage.addSkills')}
            </button>
          </div>
        )}
      </div>

      {(
        <div className="relative mt-5 shrink-0">
          <span className="pointer-events-none absolute left-3.5 top-1/2 flex -translate-y-1/2 text-[var(--text-muted)]">
            <Search theme="outline" size={16} />
          </span>
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={tab === 'agents' ? t('skills.skillsPage.searchSkillsAgentsOrKeywords') : t('skills.skillsPage.searchSkillsByNameDescription')}
            className="h-10 w-full rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] pl-10 pr-3 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
          />
        </div>
      )}

      {/* A SKILL.md that could not be read is left out: said here, file and reason, rather than nothing. */}
      {tab !== 'agents' && problems.length > 0 && (
        <details className="mt-3 shrink-0 rounded-xl border border-[color-mix(in_srgb,var(--accent-warning)_35%,transparent)] bg-[color-mix(in_srgb,var(--accent-warning)_7%,transparent)] px-3.5 py-2 text-[12.5px]">
          <summary className="cursor-pointer select-none font-semibold text-[var(--text-primary)]">
            {t('skills.skillsPage.unreadable', { count: problems.length })}
          </summary>
          <p className="m-0 mt-1.5 text-[var(--text-muted)]">{t('skills.skillsPage.unreadableHint')}</p>
          <ul className="m-0 mt-1.5 flex max-h-40 list-none flex-col gap-1.5 overflow-y-auto p-0">
            {problems.map((problem) => (
              <li key={problem.path + problem.message} className="min-w-0">
                <div className="truncate font-['JetBrains_Mono','Fira_Code',monospace] text-[11.5px] text-[var(--text-secondary)]" title={problem.path}>{problem.path}</div>
                <div className="text-[var(--text-primary)]">{problem.message}</div>
              </li>
            ))}
          </ul>
        </details>
      )}

      <div className="mt-4 flex shrink-0 flex-wrap items-center justify-between gap-2">
        <div role="tablist" className="flex flex-wrap items-center gap-2">
          {tabs.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={tab === item.id}
              onClick={() => setTab(item.id)}
              className={`flex h-9 cursor-pointer items-center gap-2 rounded-full border px-4 text-[13px] font-medium ${tab === item.id ? 'border-[var(--border-strong)] bg-[var(--surface-panel)] text-[var(--text-primary)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-primary)] hover:bg-[var(--surface-hover)]'}`}
            >
              {item.label}
              <Count value={item.count ?? 0} active={tab === item.id} />
            </button>
          ))}
          <span className="mx-1 h-5 w-px bg-[var(--border-soft)]" aria-hidden="true" />
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'agents'}
            onClick={() => setTab('agents')}
            className={`h-9 cursor-pointer rounded-full border px-4 text-[13px] font-medium ${tab === 'agents' ? 'border-[var(--border-strong)] bg-[var(--surface-panel)] text-[var(--text-primary)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-primary)] hover:bg-[var(--surface-hover)]'}`}
          >
            {t('skills.skillsPage.agents')}
          </button>
        </div>
        {(
          <div className="flex items-center gap-2 text-[12.5px] text-[var(--text-muted)]">
            <SortThree theme="outline" size={14} />
            {t('skills.skillsPage.sortBy')}
            <Pick
              label={t('skills.skillsPage.sortBy')}
              value={sort === 'name' ? t('skills.skillsPage.name') : t('skills.skillsPage.status')}
              items={[
                { id: 'name', label: t('skills.skillsPage.name'), checked: sort === 'name', onSelect: () => setSort('name') },
                { id: 'status', label: t('skills.skillsPage.status'), checked: sort === 'status', onSelect: () => setSort('status') }
              ]}
            />
            {tab === 'agents' && (
              <>
                <span className="mx-1 h-5 w-px bg-[var(--border-soft)]" aria-hidden="true" />
                <Pick
                  label={t('skills.skillsPage.category')}
                  value={t(AGENT_SOURCE_LABEL[agentSource])}
                  items={[
                    { id: 'all', label: t('skills.skillsPage.allCategories'), checked: agentSource === 'all', onSelect: () => setAgentSource('all') },
                    ...agentSources.map((id) => ({ id, label: t(AGENT_SOURCE_LABEL[id]), checked: agentSource === id, onSelect: () => setAgentSource(id) }))
                  ]}
                />
              </>
            )}
          </div>
        )}
      </div>

      {error && <p className="mt-4 shrink-0 text-[12.5px] font-semibold text-[var(--accent-danger)]">{error}</p>}

      <div className="no-scrollbar min-h-0 flex-1 overflow-y-auto pb-8">
        <div>{content()}</div>
      </div>

      {importing && <ImportSkillsDialog onClose={() => setImporting(false)} onChanged={() => void reload()} />}
      {pickingFor && (
        <SkillIconPicker skillName={pickingFor.name} current={iconOf(pickingFor)} chosen={isChosen(pickingFor.name)} onPick={(icon) => choose(pickingFor.name, icon)} onClose={() => setPickingFor(null)} />
      )}
      <ToastStack toasts={toasts} />
    </section>
  )
}
