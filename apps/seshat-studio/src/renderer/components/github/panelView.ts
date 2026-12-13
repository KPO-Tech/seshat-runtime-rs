// What the panel works out of the host's answers: no React here, so the tests read it as it is.
import type { Comment, LineComment, PullAnswer, Review } from './githubRead'

/** The files whose path holds every word typed, those whose name holds them first, at most `most`. */
export function matchPaths(paths: readonly string[], typed: string, most = 100): string[] {
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean)
  if (!words.length) return []
  const named: string[] = []
  const others: string[] = []
  for (const path of paths) {
    const lower = path.toLowerCase()
    if (!words.every((word) => lower.includes(word))) continue
    const name = lower.slice(lower.lastIndexOf('/') + 1)
    ;(words.every((word) => name.includes(word)) ? named : others).push(path)
  }
  return [...named, ...others].slice(0, most)
}

export type TimelineItem =
  | { kind: 'comment'; at: string; comment: Comment }
  | { kind: 'review'; at: string; review: Review }
  | { kind: 'line'; at: string; comment: LineComment }

/**
 * What was said on a pull request, oldest first. A review that only carries comments on lines says nothing by itself:
 * its comments are shown, not it.
 */
export function timeline(answer: Pick<PullAnswer, 'comments' | 'reviews' | 'line_comments'>): TimelineItem[] {
  const items: TimelineItem[] = [
    ...answer.comments.map((comment) => ({ kind: 'comment' as const, at: comment.created_at, comment })),
    ...answer.reviews
      .filter((review) => review.state !== 'PENDING' && !(review.state === 'COMMENTED' && !review.body))
      .map((review) => ({ kind: 'review' as const, at: review.submitted_at ?? '', review })),
    ...answer.line_comments.map((comment) => ({ kind: 'line' as const, at: comment.created_at, comment })),
  ]
  return items.sort((a, b) => a.at.localeCompare(b.at))
}

const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [['year', 31_536_000], ['month', 2_592_000], ['day', 86_400], ['hour', 3600], ['minute', 60]]

/** How long ago `date` was, in the person's language. */
export function ago(date: string | null | undefined, language: string, now = Date.now()): string {
  const at = date ? Date.parse(date) : Number.NaN
  if (Number.isNaN(at)) return ''
  const seconds = (at - now) / 1000
  const format = new Intl.RelativeTimeFormat(language, { numeric: 'auto' })
  for (const [unit, size] of UNITS) {
    if (Math.abs(seconds) >= size) return format.format(Math.round(seconds / size), unit)
  }
  return format.format(Math.round(seconds), 'second')
}

export type CheckState = 'passing' | 'failing' | 'pending' | 'neutral'

/** Where a run, a job or a step stands, from its status and its conclusion, as the host reads a check. */
export function checkState(status: string, conclusion?: string | null): CheckState {
  if (status !== 'completed') return 'pending'
  if (conclusion === 'success') return 'passing'
  return ['failure', 'timed_out', 'cancelled', 'action_required', 'startup_failure'].includes(conclusion ?? '') ? 'failing' : 'neutral'
}

/** A file's size in the person's language. */
export function fileSize(bytes: number, language: string): string {
  const units = ['byte', 'kilobyte', 'megabyte', 'gigabyte'] as const
  let size = bytes
  let unit = 0
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024
    unit++
  }
  return new Intl.NumberFormat(language, { style: 'unit', unit: units[unit], maximumFractionDigits: 1 }).format(size)
}

/** The branches of a repository as the panel chooses among them. */
export type Branches = {
  names: string[]
  /** The repository's default branch. */
  fallback: string
  /** The branch the project's folder is on, when it is on one. */
  local: string | null
  /** GitHub's list was cut. */
  truncated: boolean
}

/** The branch Source and History open on: the project's own when GitHub has it, else the default one. */
export function preferredBranch(branches: Pick<Branches, 'names' | 'fallback' | 'local'>): string {
  const { local, names, fallback } = branches
  return local && names.includes(local) ? local : fallback
}

/** What of the panel says which page of GitHub is shown. */
export type Shown = {
  tab: 'source' | 'history' | 'pulls' | 'issues' | 'actions' | 'releases'
  source: { file: string | null }
  history: { commit: string | null; compare: string | null }
  pulls: { open: number | null }
  issues: { open: number | null }
  actions: { run: { url: string } | null }
}

/** The page of GitHub of what the panel shows, of the repository at `repository`, its branch being `at`. */
export function placeUrl(repository: string, shown: Shown, at: string): string {
  const encoded = (path: string) => path.split('/').map(encodeURIComponent).join('/')
  switch (shown.tab) {
    case 'source': {
      const { file } = shown.source
      return file ? `${repository}/blob/${encoded(at)}/${encoded(file)}` : `${repository}/tree/${encoded(at)}`
    }
    case 'history': {
      const { commit, compare } = shown.history
      if (commit) return `${repository}/commit/${encodeURIComponent(commit)}`
      if (compare && compare !== at) return `${repository}/compare/${encoded(compare)}...${encoded(at)}`
      return `${repository}/commits/${encoded(at)}`
    }
    case 'pulls':
      return shown.pulls.open === null ? `${repository}/pulls` : `${repository}/pull/${shown.pulls.open}`
    case 'issues':
      return shown.issues.open === null ? `${repository}/issues` : `${repository}/issues/${shown.issues.open}`
    case 'actions':
      return shown.actions.run?.url ?? `${repository}/actions`
    default:
      return `${repository}/releases`
  }
}

/** A job that ended without running a step, and was not skipped: GitHub never started it, and keeps no log of it. */
export function neverStarted(job: { status: string; conclusion?: string | null; steps: unknown[] }): boolean {
  return job.status === 'completed' && job.steps.length === 0 && job.conclusion !== 'skipped'
}

/** The first line of a commit's message. */
export function subject(message: string): string {
  return message.split('\n', 1)[0] ?? ''
}
