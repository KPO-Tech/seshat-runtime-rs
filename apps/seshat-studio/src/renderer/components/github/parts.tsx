// The pieces the views of the GitHub panel share.
import type { ReactNode } from 'react'
import { Branch, CheckOne, CloseOne, Github, Left, Merge, Record } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { Picture } from '@renderer/components/plugins/github/Picture'
import { openInBrowser } from '@renderer/components/plugins/github/openInBrowser'
import type { ItemState, Label, Person } from './githubRead'
import type { GitHubReadState } from './useGitHubRead'
import { ago } from './panelView'

export const BUTTON = 'h-7 shrink-0 cursor-pointer rounded-[7px] border border-[var(--border-soft)] bg-transparent px-2.5 text-[12px] font-semibold text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] disabled:cursor-default disabled:opacity-40'
export const ROW = 'flex w-full cursor-pointer items-start gap-2 border-0 border-b border-[var(--border-soft)] bg-transparent px-3 py-2 text-left text-[12.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]'
export const MUTED = 'text-[11.5px] text-[var(--text-muted)]'
export const FIELD = 'h-7 min-w-0 rounded-[7px] border border-[var(--border-soft)] bg-[var(--surface-muted)] px-2 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]'

export function Note({ children }: { children: ReactNode }) {
  return <p className="m-0 px-3 py-6 text-center text-[12px] text-[var(--text-muted)]">{children}</p>
}

/** What a view shows before its answer, or when none came; its content once there is one, a failed refresh said above it. */
export function Answer<T>({ read, children }: { read: GitHubReadState<T>; children: (data: T) => ReactNode }) {
  const { t } = useTranslation('github')
  if (read.data === null) {
    if (read.error) {
      return (
        <div className="flex flex-col items-center gap-2 px-3 py-6">
          <p role="alert" className="m-0 text-center text-[12px] text-[var(--accent-danger)]">{read.error}</p>
          <button type="button" className={BUTTON} onClick={read.reload}>{t('retry')}</button>
        </div>
      )
    }
    return <Note>{t('loading')}</Note>
  }
  return (
    <>
      {read.error && <p role="alert" className="m-0 px-3 py-1 text-[11.5px] text-[var(--accent-danger)]">{read.error}</p>}
      {children(read.data)}
    </>
  )
}

const STATE_COLORS: Record<ItemState, string> = {
  open: 'text-[var(--accent-success,#3fb950)]',
  draft: 'text-[var(--text-muted)]',
  closed: 'text-[var(--accent-danger)]',
  merged: 'text-[#a371f7]',
}

export function StateIcon({ state, kind }: { state: ItemState; kind: 'pull' | 'issue' }) {
  const { t } = useTranslation('github')
  const icon = kind === 'issue'
    ? (state === 'open' ? <Record size={14} /> : <CheckOne size={14} />)
    : state === 'merged' ? <Merge size={14} /> : state === 'closed' ? <CloseOne size={14} /> : <Branch size={14} />
  // An issue closed is done, as GitHub shows it: only a pull request closed without being merged reads as refused.
  const color = kind === 'issue' && state === 'closed' ? STATE_COLORS.merged : STATE_COLORS[state]
  return <span className={`mt-0.5 flex shrink-0 ${color}`} title={t(`state.${state}`)} aria-label={t(`state.${state}`)}>{icon}</span>
}

export function Labels({ labels }: { labels: Label[] }) {
  return (
    <>
      {labels.map((label) => {
        const color = /^[0-9a-f]{6}$/i.test(label.color ?? '') ? `#${label.color}` : undefined
        return (
          <span key={label.name} className="inline-flex items-center gap-1 rounded-full border border-[var(--border-soft)] px-1.5 text-[10.5px] text-[var(--text-secondary)]" style={color ? { borderColor: color } : undefined}>
            {color && <span className="size-1.5 rounded-full" style={{ background: color }} />}
            {label.name}
          </span>
        )
      })}
    </>
  )
}

export function Author({ user, date, name }: { user?: Person | null; date?: string | null; name?: string | null }) {
  const { t, i18n } = useTranslation('github')
  const shown = user?.login ?? name ?? t('someone')
  return (
    <span className={`inline-flex items-center gap-1.5 ${MUTED}`}>
      <Picture url={user?.avatar_url ?? undefined} name={shown} className="size-4 !text-[9px]" />
      <span className="font-semibold text-[var(--text-secondary)]">{shown}</span>
      {date && <time dateTime={date} title={new Date(date).toLocaleString(i18n.language)}>{ago(date, i18n.language)}</time>}
    </span>
  )
}

/** Text written by others on GitHub: drawn as untrusted. */
export function Written({ text, empty }: { text?: string | null; empty?: string }) {
  if (!text?.trim()) return empty ? <p className={`m-0 italic ${MUTED}`}>{empty}</p> : null
  return <MarkdownView untrusted className="break-words !text-[13px]">{text}</MarkdownView>
}

export function OnGitHub({ url }: { url: string }) {
  const { t } = useTranslation('github')
  return (
    <button type="button" className={`${BUTTON} inline-flex items-center gap-1.5`} onClick={() => void openInBrowser(url)} title={t('openOnGitHub')}>
      <Github size={12} />
      GitHub
    </button>
  )
}

export function Chips<T extends string>({ chosen, options, onChoose }: { chosen: T; options: { id: T; label: string }[]; onChoose: (id: T) => void }) {
  return (
    <div role="tablist" className="flex shrink-0 gap-0.5 rounded-[8px] bg-[var(--surface-muted)] p-0.5">
      {options.map((option) => (
        <button
          key={option.id}
          type="button"
          role="tab"
          aria-selected={option.id === chosen}
          className={`h-6 cursor-pointer rounded-[6px] border-0 px-2 text-[11.5px] font-semibold ${option.id === chosen ? 'bg-[var(--accent-primary)] text-app-on-primary' : 'bg-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}`}
          onClick={() => onChoose(option.id)}
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}

export function Pages({ page, more, onPage }: { page: number; more: boolean; onPage: (page: number) => void }) {
  const { t } = useTranslation('github')
  if (page === 1 && !more) return null
  return (
    <div className="flex items-center justify-center gap-3 px-3 py-2">
      <button type="button" className={BUTTON} disabled={page <= 1} onClick={() => onPage(page - 1)}>{t('previous')}</button>
      <span className={MUTED}>{t('page', { page })}</span>
      <button type="button" className={BUTTON} disabled={!more} onClick={() => onPage(page + 1)}>{t('next')}</button>
    </div>
  )
}

/** The head of one thing open: the way back to its list beside what names it. */
export function Heading({ onBack, children }: { onBack: () => void; children?: ReactNode }) {
  const { t } = useTranslation('github')
  return (
    <div className="flex shrink-0 items-start gap-2 px-3 pb-2 pt-2.5">
      <button
        type="button"
        className="-mt-0.5 flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-[7px] border-0 bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
        title={t('back')}
        aria-label={t('back')}
        onClick={onBack}
      >
        <Left size={15} />
      </button>
      <div className="min-w-0 flex-1">{children}</div>
    </div>
  )
}
