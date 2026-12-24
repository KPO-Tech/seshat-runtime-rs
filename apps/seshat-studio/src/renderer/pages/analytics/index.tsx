import { useEffect, useMemo, useState } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { ChartHistogram, Down, Folder, FolderOpen, Upload } from '@icon-park/react'
import { AnalyticsLogo } from '@renderer/components/brand/AnalyticsLogo'
import { HomeWaves } from '@renderer/pages/HomeStage'
import { Dropdown, type DropdownItem } from '@renderer/components/ui/Dropdown'
import { NewChat } from '@renderer/pages/Home'
import { native } from '@renderer/native'
import { useSessionStore } from '@renderer/stores/session'
import { useProjectsStore } from '@renderer/stores/projects'
import { listProjects } from '@renderer/lib/projects'
import { agoLabel, ANALYTICS_SOURCE, CHOSEN_PROJECT_KEY, chosenProject, recentAnalyses } from '@renderer/lib/analyticsHome'

const DATA_EXTENSIONS = ['csv', 'tsv', 'txt', 'xlsx', 'xlsm', 'parquet']

const readChosen = () => {
  try {
    return window.localStorage.getItem(CHOSEN_PROJECT_KEY)
  } catch {
    return null
  }
}

/**
 * The Analytics home (phase 33, 33.3a): a question box in the middle, the project it is asked in on a chip, ways to add data under it, then the
 * recent analyses. Until a project is chosen the box is greyed and one button stands in its place: nothing is created behind the person's back.
 */
export function AnalyticsPage() {
  const { t, i18n } = useTranslation('shell')
  const navigate = useNavigate()
  const sessions = useSessionStore((state) => state.sessions)
  const streaming = useSessionStore((state) => state.isStreamingBySession)
  const setActive = useSessionStore((state) => state.setActive)
  const stored = useProjectsStore((state) => state.projects)
  const [now, setNow] = useState(() => Date.now())
  const [savedId, setSavedId] = useState<string | null>(readChosen)
  const [note, setNote] = useState('')

  useEffect(() => {
    void useProjectsStore.getState().load().catch(() => undefined)
  }, [])
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [])

  const projects = useMemo(() => listProjects(stored, sessions, streaming), [stored, sessions, streaming])
  const recent = useMemo(() => recentAnalyses(sessions, projects, 50), [sessions, projects])
  const project = chosenProject(stored, savedId)

  const choose = (id: string) => {
    setSavedId(id)
    setNote('')
    try {
      window.localStorage.setItem(CHOSEN_PROJECT_KEY, id)
    } catch {
      // the choice is only not remembered
    }
  }

  const linkFolder = async () => {
    const result = await native?.dialog?.openDirectory?.()
    if (!result || result.canceled || !result.filePaths?.length) return
    const added = await useProjectsStore.getState().add(result.filePaths[0])
    choose(added.id)
  }

  const sendFiles = async () => {
    if (!project || !native?.copyDataFiles) return
    const picked = await native.selectFile({ filters: [{ name: 'Data', extensions: DATA_EXTENSIONS }], properties: ['openFile', 'multiSelections'] })
    if (picked.canceled || picked.filePaths.length === 0) return
    const done = await native.copyDataFiles(picked.filePaths, project.path)
    const lines: string[] = []
    if (done.copied.length) lines.push(t('pages.analytics.copied', { count: done.copied.length }))
    const names = (reason: 'type' | 'failed') => done.skipped.filter((item) => item.reason === reason).map((item) => item.name).join(', ')
    if (names('type')) lines.push(t('pages.analytics.skippedType', { names: names('type') }))
    if (names('failed')) lines.push(t('pages.analytics.skippedFailed', { names: names('failed') }))
    setNote(lines.join(' '))
  }

  const open = (id: string) => {
    setActive(id)
    navigate(`/conversation/${id}`)
  }

  const items: DropdownItem[] = [
    ...stored
      .filter((item) => !item.archived)
      .map((item) => ({ id: item.id, label: item.name, checked: item.id === project?.id, onSelect: () => choose(item.id) })),
    { id: 'link', label: t('pages.analytics.linkFolder'), icon: <FolderOpen size={14} />, onSelect: () => void linkFolder() }
  ]

  const heading = (
    <header className="flex flex-col items-center text-center">
      <div className="home-logo" aria-hidden="true">
        <AnalyticsLogo size={104} />
      </div>
      <div className="mt-1 text-[13px] font-semibold uppercase tracking-[0.18em] text-[var(--text-muted)]">{t('pages.analytics.brandName')}</div>
      <h1 className="home-greeting">
        {t('pages.analytics.headingLead')} <span className="text-[var(--accent-text)]">{t('pages.analytics.headingAccent')}</span>
        {t('pages.analytics.headingEnd')}
      </h1>
    </header>
  )

  const starts = [
    { label: t('pages.analytics.starts.describe'), prompt: t('pages.analytics.starts.describePrompt') },
    { label: t('pages.analytics.starts.problems'), prompt: t('pages.analytics.starts.problemsPrompt') },
    { label: t('pages.analytics.starts.compare'), prompt: t('pages.analytics.starts.comparePrompt') }
  ]

  // Under the input: the project it is asked in, the ways to add data, what was started before. Same chips as the start page's.
  const below = (fill?: (prompt: string) => void) => (
    <div className="flex flex-col items-center gap-5">
      {project && fill && (
        <div className="home-starts">
          {starts.map((start) => (
            <button key={start.label} type="button" className="home-start" onClick={() => fill(start.prompt)}>
              <span className="home-start-icon">
                <ChartHistogram theme="outline" size={18} />
              </span>
              <span>{start.label}</span>
            </button>
          ))}
        </div>
      )}
      <div className="home-starts">
        <Dropdown
          align="left"
          label={t('pages.analytics.chooseProject')}
          items={items}
          trigger={({ toggle }) => (
            <button type="button" onClick={toggle} className="home-start" aria-label={t('pages.analytics.chooseProject')}>
              <span className="home-start-icon">
                <Folder theme="outline" size={18} />
              </span>
              <span className="max-w-[240px] truncate">{project?.name ?? t('pages.analytics.chooseProject')}</span>
              <Down size={12} />
            </button>
          )}
        />
        <button type="button" className="home-start disabled:cursor-not-allowed disabled:opacity-40" onClick={() => void sendFiles()} disabled={!project || !native?.copyDataFiles} title={project ? t('pages.analytics.sendFilesTooltip') : t('pages.analytics.noProjectToSend')}>
          <span className="home-start-icon">
            <Upload theme="outline" size={18} />
          </span>
          <span>{t('pages.analytics.sendFiles')}</span>
        </button>
        <button type="button" className="home-start" onClick={() => void linkFolder()} title={t('pages.analytics.linkFolderTooltip')}>
          <span className="home-start-icon">
            <FolderOpen theme="outline" size={18} />
          </span>
          <span>{t('pages.analytics.linkFolder')}</span>
        </button>
      </div>
      {note && <p className="m-0 text-center text-[12px] text-[var(--text-muted)]">{note}</p>}
      {recent.length > 0 && (
        <div className="w-full">
          <h2 className="mb-2 mt-2 text-center text-[12px] font-medium uppercase tracking-wide text-[var(--text-muted)]">{t('pages.analytics.recent')}</h2>
          <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
            {recent.slice(0, 4).map((analysis) => (
              <li key={analysis.id}>
                <button type="button" onClick={() => open(analysis.id)} className="flex w-full cursor-pointer items-center gap-3 rounded-[10px] border-0 bg-transparent px-3 py-1.5 text-left hover:bg-[var(--surface-muted)]">
                  <ChartHistogram size={14} />
                  <span className="min-w-0 flex-1 truncate text-[13px]">{analysis.title}</span>
                  <span className="shrink-0 text-[12px] text-[var(--text-muted)]">
                    {analysis.projectName ? `${t('pages.analytics.inProject')} ${analysis.projectName} · ` : ''}
                    {agoLabel(analysis.updatedAt, now, i18n.language)}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  )

  if (project) {
    return (
      <div className="home-root">
        <NewChat key={project.id} variant="home" fixedProjectPath={project.path} source={ANALYTICS_SOURCE} placeholder={t('pages.analytics.askPlaceholder')} heading={heading} below={(fill) => below(fill)} />
      </div>
    )
  }

  return (
    <div className="home-root">
      <div className="home-hero">
        <HomeWaves />
        <div className="home-hero-inner">
          {heading}
          <div className="home-composer">
            <div aria-disabled="true" className="rounded-[18px] border border-[var(--border-soft)] bg-[var(--surface-panel)] px-5 py-4 opacity-60">
              <p className="m-0 text-[15px] text-[var(--text-muted)]">{t('pages.analytics.greyedHint')}</p>
            </div>
            <div className="mt-3 flex justify-center">
              <button type="button" className="home-start" onClick={() => void linkFolder()}>
                <span className="home-start-icon">
                  <FolderOpen theme="outline" size={18} />
                </span>
                <span>{t('pages.analytics.chooseOrLink')}</span>
              </button>
            </div>
          </div>
          {below()}
        </div>
      </div>
    </div>
  )
}
