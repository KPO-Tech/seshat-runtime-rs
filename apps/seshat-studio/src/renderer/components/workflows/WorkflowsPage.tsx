import { Fragment, useMemo, useState } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { Application, Branch, Down, ListView, Play, Right, Search, SortThree } from '@icon-park/react'
import { PageTitle } from '@renderer/components/ui/PageTitle'
import { readChoice, saveChoice } from '@renderer/lib/persistedChoice'
import { Dropdown } from '@renderer/components/ui/Dropdown'
import type { Workflow } from '@renderer/components/chat/workflow/runTypes'
import { StepIcon, WorkflowIcon } from './workflowIcons'
import { useWorkflows } from './useWorkflows'
import { arrange, countFilters, FILTERS, opensPullRequest, SORTS, type WorkflowFilter, type WorkflowSort } from './workflowsView'

// The same page as Plugins and Skills: their header, their search, their pills with counts, their sort and their grid or list.
type Layout = 'grid' | 'list'
const LAYOUT_KEY = 'seshat.workflows.layout'
const LAYOUTS = ['grid', 'list'] as const

const STATE = 'flex items-center justify-center py-16 text-[13px] font-semibold text-[var(--text-muted)]'

function Count({ value, active }: { value: number; active?: boolean }) {
  return <span className={`rounded-full bg-[var(--surface-muted)] px-1.5 py-0.5 text-[11px] leading-none ${active ? 'text-[var(--text-primary)]' : 'text-[var(--text-muted)]'}`}>{value}</span>
}

/** The steps of a workflow in the order the run goes: a chip each, with a chevron between two. */
function Flow({ workflow, compact, dense }: { workflow: Workflow; compact?: boolean; dense?: boolean }) {
  const { t } = useTranslation('workflows')
  return (
    <ol className={`m-0 flex list-none flex-wrap items-center p-0 ${dense ? 'min-h-[26px] gap-x-0.5 gap-y-1' : 'gap-x-1 gap-y-1.5'}`}>
      {workflow.steps.map((step, index) => {
        const name = t(`steps.${step.kind}.name`, { defaultValue: step.kind })
        const icons = compact || dense
        return (
          <Fragment key={index}>
            {index > 0 && (
              <li aria-hidden className="flex text-[var(--text-faint)]">
                <Right theme="outline" size={dense ? 10 : 12} />
              </li>
            )}
            <li title={name} className={`flex items-center gap-1.5 rounded-lg bg-[var(--surface-muted)] text-[var(--text-secondary)] ${dense ? 'size-[26px] justify-center' : compact ? 'size-7 justify-center' : 'h-7 px-2.5 text-[12px]'}`}>
              <StepIcon kind={step.kind} size={icons ? 14 : 13} />
              {!icons && name}
            </li>
          </Fragment>
        )
      })}
    </ol>
  )
}

function Badge({ workflow }: { workflow: Workflow }) {
  const { t } = useTranslation('workflows')
  const pullRequest = opensPullRequest(workflow)
  return (
    <span className={`shrink-0 rounded-md px-2 py-0.5 text-[11px] font-medium ${pullRequest ? 'bg-[var(--accent-subtle)] text-[var(--accent-text)]' : 'bg-[var(--surface-muted)] text-[var(--text-secondary)]'}`}>
      {pullRequest ? t('page.badge.pull_request') : t('page.badge.in_place')}
    </span>
  )
}

function OpenButton({ workflow, className }: { workflow: Workflow; className: string }) {
  const { t } = useTranslation('workflows')
  const navigate = useNavigate()
  return (
    <button type="button" onClick={() => navigate(`/workflows/${encodeURIComponent(workflow.id)}`)} className={`flex cursor-pointer items-center justify-center gap-2 rounded-xl border border-[var(--border-soft)] bg-transparent text-[13px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] ${className}`}>
      <Play theme="outline" size={13} />
      {t('page.open')}
    </button>
  )
}

function Facts({ workflow }: { workflow: Workflow }) {
  const { t } = useTranslation('workflows')
  return (
    <div className="mt-0.5 text-[12px] text-[var(--text-muted)]">
      {t('page.steps', { count: workflow.steps.length })}
      {workflow.max_rounds > 1 && ` · ${t('page.rounds', { count: workflow.max_rounds })}`}
    </div>
  )
}

/** The card of a workflow: the same size as a plugin's (its padding, its 52 px tile, two lines of description, a row of tags, a button). */
function WorkflowCard({ workflow }: { workflow: Workflow }) {
  return (
    <article className="flex min-w-0 flex-col rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-[52px] shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]">
          <WorkflowIcon name={workflow.icon} size={26} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            <h3 className="m-0 max-w-full truncate text-[14px] font-semibold text-[var(--text-primary)]">{workflow.name}</h3>
            <Badge workflow={workflow} />
          </div>
          <p className="m-0 mt-1 line-clamp-2 min-h-[38px] text-[12.5px] leading-[19px] text-[var(--text-secondary)]" title={workflow.description}>
            {workflow.description}
          </p>
        </div>
      </div>
      <div className="mt-3">
        <Flow workflow={workflow} dense />
      </div>
      <div className="mt-3 flex">
        <OpenButton workflow={workflow} className="h-9 flex-1" />
      </div>
    </article>
  )
}

function WorkflowRow({ workflow }: { workflow: Workflow }) {
  return (
    <div className="flex min-w-0 items-center gap-4 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-4 py-3.5">
      <span className="flex size-11 shrink-0 items-center justify-center rounded-xl bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]">
        <WorkflowIcon name={workflow.icon} size={22} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-[14.5px] font-semibold text-[var(--text-primary)]">{workflow.name}</span>
          <Badge workflow={workflow} />
        </div>
        <p className="m-0 mt-0.5 truncate text-[12.5px] text-[var(--text-secondary)]">{workflow.description}</p>
      </div>
      <div className="hidden shrink-0 lg:block">
        <Flow workflow={workflow} compact />
      </div>
      <OpenButton workflow={workflow} className="h-9 shrink-0 px-4" />
    </div>
  )
}

export function WorkflowsPage() {
  const { t } = useTranslation('workflows')
  const { workflows, loading, error, reload } = useWorkflows()
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<WorkflowFilter>('all')
  const [sort, setSort] = useState<WorkflowSort>('name')
  // Cards at first, and the person's own choice after that, kept between two starts.
  const [layout, setLayoutState] = useState<Layout>(() => readChoice<Layout>(LAYOUT_KEY, LAYOUTS, 'grid'))
  const setLayout = (next: Layout) => {
    setLayoutState(next)
    saveChoice(LAYOUT_KEY, next)
  }

  const counts = useMemo(() => countFilters(workflows), [workflows])
  const stepName = (kind: string) => t(`steps.${kind}.name`, { defaultValue: kind })
  const shown = useMemo(() => arrange(workflows, { query, filter, sort }, stepName), [workflows, query, filter, sort, t]) // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <section className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden px-8 pt-5">
      <header className="flex shrink-0 items-center gap-3.5">
        <span className="flex size-12 shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]">
          <Branch theme="filled" size={24} fill="currentColor" />
        </span>
        <div className="min-w-0">
          <PageTitle>{t('page.title')}</PageTitle>
          <p className="m-0 mt-0.5 text-[13px] text-[var(--text-muted)]">{t('page.subtitle')}</p>
        </div>
      </header>

      <div className="relative mt-5 shrink-0">
        <span className="pointer-events-none absolute left-3.5 top-1/2 flex -translate-y-1/2 text-[var(--text-muted)]">
          <Search theme="outline" size={16} />
        </span>
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t('page.search')}
          aria-label={t('page.search')}
          className="h-10 w-full rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] pl-10 pr-3 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
        />
      </div>

      <div className="mt-4 flex shrink-0 flex-wrap items-center justify-between gap-2">
        <div role="tablist" className="flex flex-wrap items-center gap-2">
          {FILTERS.map((id) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={filter === id}
              onClick={() => setFilter(id)}
              className={`flex h-9 cursor-pointer items-center gap-2 rounded-full border px-4 text-[13px] font-medium ${filter === id ? 'border-[var(--border-strong)] bg-[var(--surface-panel)] text-[var(--text-primary)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'}`}
            >
              {t(`page.filter.${id}`)}
              <Count value={counts[id]} active={filter === id} />
            </button>
          ))}
        </div>
        <div className="flex items-center gap-2 text-[12.5px] text-[var(--text-muted)]">
          <SortThree theme="outline" size={14} />
          {t('page.sortBy')}
          <Dropdown
            label={t('page.sortBy')}
            items={SORTS.map((id) => ({ id, label: t(`page.sort.${id}`), checked: sort === id, onSelect: () => setSort(id) }))}
            trigger={({ toggle }) => (
              <button type="button" onClick={toggle} className="flex h-8 cursor-pointer items-center gap-2 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 text-[12.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
                {t(`page.sort.${sort}`)}
                <Down theme="outline" size={12} />
              </button>
            )}
          />
          <div className="ml-1 flex rounded-lg border border-[var(--border-soft)] p-0.5" role="group" aria-label={t('page.layout')}>
            {([['grid', Application], ['list', ListView]] as const).map(([id, Icon]) => (
              <button
                key={id}
                type="button"
                aria-label={t(`page.layouts.${id}`)}
                aria-pressed={layout === id}
                onClick={() => setLayout(id)}
                className={`flex size-7 cursor-pointer items-center justify-center rounded-md border-0 ${layout === id ? 'bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)]'}`}
              >
                <Icon theme="outline" size={15} />
              </button>
            ))}
          </div>
        </div>
      </div>

      <div className="no-scrollbar mt-4 min-h-0 flex-1 overflow-y-auto pb-8">
        {loading && <div className={STATE}>{t('page.loading')}</div>}
        {error && (
          <div className={`${STATE} gap-3`}>
            <span className="text-[var(--accent-danger)]">{t('page.error')}</span>
            <button type="button" onClick={() => void reload()} className="h-8 cursor-pointer rounded-lg border border-[var(--border-soft)] bg-transparent px-3 text-[13px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
              {t('page.retry')}
            </button>
          </div>
        )}
        {!loading && !error && shown.length === 0 && <div className={STATE}>{workflows.length === 0 ? t('page.empty') : t('page.noMatch')}</div>}
        {shown.length > 0 && (
          <div className={layout === 'grid' ? 'grid grid-cols-[repeat(auto-fill,minmax(290px,1fr))] gap-3' : 'grid grid-cols-[minmax(0,1fr)] gap-2.5'}>
            {shown.map((workflow) => (layout === 'grid' ? <WorkflowCard key={workflow.id} workflow={workflow} /> : <WorkflowRow key={workflow.id} workflow={workflow} />))}
          </div>
        )}
      </div>
    </section>
  )
}
