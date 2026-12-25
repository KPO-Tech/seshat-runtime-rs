import { useState, type ReactNode } from 'react'
import { UNTITLED_SESSION_TITLE } from '@renderer/lib/sessionTitle'
import type { ProjectSummary } from '@renderer/lib/projects'
import { relativeTime } from '@renderer/lib/projectsView'
import type { ChatSession } from '@renderer/stores/session'
import { NewChat, type NewChatSuggestion } from '@renderer/pages/Home'
import { ChartHistogram } from '@icon-park/react'
import { ANALYTICS_SOURCE, isAnalysis } from '@renderer/lib/analyticsHome'
import { BookOpen, FileText, Folder, Play, Search, Time } from '../icons'
import { TagList } from '../ProjectCard'
import { BriefCard } from './BriefCard'
import { MethodRow } from './MethodRow'
import { useTranslation } from 'react-i18next'

type Props = {
  project: ProjectSummary
  /** The host's id of the project when it registered it: only such a project has a brief. */
  briefProjectId?: string
  sessions: ChatSession[]
  streaming: Record<string, boolean>
  now: number
  autoFocus: boolean
  onOpenSession: (id: string) => void
  onViewAll: () => void
  onEdit: () => void
}

const SUGGESTIONS: NewChatSuggestion[] = [
  { icon: <Folder size={14} />, label: 'Explore the project structure', prompt: 'Explore the structure of this project and explain what it contains.' },
  { icon: <FileText size={14} />, label: 'Analyze the data folder', prompt: 'Analyze the data folder of this project and summarize what it holds.' },
  { icon: <BookOpen size={14} />, label: 'Explain this codebase', prompt: 'Explain this codebase: its main parts and how they fit together.' },
  { icon: <Play size={14} />, label: 'Help me improve this project', prompt: 'Help me improve this project: suggest what to do next, in order of value.' },
  { icon: <Search size={14} />, label: 'Find potential issues', prompt: 'Look for potential issues in this project: bugs, risks and missing pieces.' }
]

const LISTED = 8

type Mode = 'chat' | 'analysis'

function Card({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="mb-3 flex items-center justify-between">
        <h2 className="m-0 text-[13px] font-semibold text-[var(--text-primary)]">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  )
}

/**
 * The home of a project: what it is, the input to begin a conversation in it (the folder is the project's), and what was asked before.
 * A conversation begun here is held in the folder of the project, like one begun from the start page with that folder chosen.
 */
export function OverviewTab({ project, briefProjectId, sessions, streaming, now, autoFocus, onOpenSession, onViewAll, onEdit }: Props) {
  const { t } = useTranslation('shell')
  const listed = sessions.slice(0, LISTED)
  // What the input begins: an ordinary conversation, or an analysis (a session the host marks "analytics", phase 33).
  const [mode, setMode] = useState<Mode>('chat')
  const analysisStarts: NewChatSuggestion[] = [
    { icon: <ChartHistogram size={14} />, label: t('pages.analytics.starts.describe'), prompt: t('pages.analytics.starts.describePrompt') },
    { icon: <ChartHistogram size={14} />, label: t('pages.analytics.starts.problems'), prompt: t('pages.analytics.starts.problemsPrompt') },
    { icon: <ChartHistogram size={14} />, label: t('pages.analytics.starts.compare'), prompt: t('pages.analytics.starts.comparePrompt') }
  ]
  return (
    <div className="no-scrollbar flex min-w-0 flex-1 flex-col gap-3 overflow-y-auto">
      {briefProjectId && <BriefCard key={briefProjectId} projectId={briefProjectId} />}
      {briefProjectId && <MethodRow key={`method-${briefProjectId}`} projectId={briefProjectId} />}

      <Card
        title={t('pages.projects.detail.overviewTab.askAboutThisProject')}
        action={
          <div role="group" aria-label={t('pages.analytics.modeLabel')} className="flex rounded-lg bg-[var(--surface-muted)] p-0.5">
            {(['chat', 'analysis'] as const).map((item) => (
              <button
                key={item}
                type="button"
                aria-pressed={mode === item}
                onClick={() => setMode(item)}
                className={`cursor-pointer rounded-md border-0 px-2.5 py-1 text-[12px] font-medium ${mode === item ? 'bg-[var(--surface-panel)] text-[var(--text-primary)]' : 'bg-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'}`}
              >
                {t(item === 'chat' ? 'pages.analytics.modeChat' : 'pages.analytics.modeAnalysis')}
              </button>
            ))}
          </div>
        }
      >
        <NewChat
          key={mode}
          variant="project"
          fixedProjectPath={project.rootPath}
          source={mode === 'analysis' ? ANALYTICS_SOURCE : undefined}
          placeholder={mode === 'analysis' ? t('pages.analytics.askPlaceholder') : t('pages.projects.detail.overviewTab.askAboutThisProject2')}
          suggestions={mode === 'analysis' ? analysisStarts : SUGGESTIONS}
          autoFocus={autoFocus}
        />
      </Card>

      {(project.description || project.tags.length > 0) && (
        <Card
          title={t('pages.projects.detail.overviewTab.about')}
          action={
            <button type="button" onClick={onEdit} className="cursor-pointer border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--accent-text)] hover:underline">
              {t('pages.projects.detail.overviewTab.edit')}
            </button>
          }
        >
          {project.description && <p className="m-0 mb-2 text-[13px] leading-[1.6] text-[var(--text-secondary)]">{project.description}</p>}
          <TagList tags={project.tags} />
        </Card>
      )}

      <Card
        title={t('pages.projects.detail.overviewTab.whatYouAsked')}
        action={
          sessions.length > 0 ? (
            <button type="button" onClick={onViewAll} className="cursor-pointer border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--accent-text)] hover:underline">
              {sessions.length > listed.length ? t('pages.projects.detail.overviewTab.viewAllTotal', { total: sessions.length }) : t('pages.projects.detail.overviewTab.viewAll')}
            </button>
          ) : undefined
        }
      >
        {listed.length === 0 ? (
          <p className="m-0 text-[12.5px] leading-[1.6] text-[var(--text-muted)]">{t('pages.projects.detail.overviewTab.nothingYetWhatYouAsk')}</p>
        ) : (
          listed.map((session) => (
            <button key={session.id} type="button" onClick={() => onOpenSession(session.id)} className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-md border-0 bg-transparent px-1.5 py-1.5 text-left hover:bg-[var(--surface-hover)]">
              <span className="flex min-w-0 items-center gap-2">
                <span className="shrink-0 text-[var(--text-muted)]">
                  {isAnalysis(session) ? <ChartHistogram size={13} /> : <Time size={13} />}
                </span>
                <span className="truncate text-[13px] text-[var(--text-primary)]">{session.title || UNTITLED_SESSION_TITLE}</span>
                {streaming[session.id] && (
                  <span className="inline-flex shrink-0 items-center gap-1 text-[10.5px] font-medium text-[var(--accent-success)]">
                    <span className="size-1.5 rounded-full bg-current" style={{ animation: 'pulse-opacity 1.1s ease-in-out infinite' }} />
                    {t('pages.projects.detail.overviewTab.working')}
                  </span>
                )}
              </span>
              <span className="shrink-0 text-[11.5px] text-[var(--text-muted)]">{relativeTime(session.updatedAt || session.createdAt, now)}</span>
            </button>
          ))
        )}
      </Card>
    </div>
  )
}
