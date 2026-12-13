// What the panel asks the host about a project's repository (22.2, 22.3), and what it answers. Everything in an answer
// was written by others on GitHub.
import { api } from '@renderer/api/client'

export type ListState = 'open' | 'closed' | 'merged' | 'all'

export type GitHubQuestion =
  | { what: 'tree'; path: string; at: string }
  | { what: 'file'; path: string; at: string }
  | { what: 'paths'; at: string }
  | { what: 'pulls'; state: ListState; search?: string; page: number }
  | { what: 'pull'; number: number }
  | { what: 'pull_files'; number: number }
  | { what: 'pull_commits'; number: number }
  | { what: 'pull_checks'; number: number }
  | { what: 'issues'; state: ListState; search?: string; page: number }
  | { what: 'issue'; number: number }
  | { what: 'commits'; at: string; path?: string; page: number }
  | { what: 'commit'; sha: string }
  | { what: 'compare'; base: string; head: string }
  | { what: 'runs'; branch?: string; page: number }
  | { what: 'jobs'; run: number }
  | { what: 'job_log'; job: number }
  | { what: 'job_notes'; job: number }
  | { what: 'lines'; at: string }
  | { what: 'releases'; page: number }

export type Person = { login: string; avatar_url?: string | null }
export type Label = { name: string; color?: string | null }
export type ItemState = 'open' | 'draft' | 'closed' | 'merged'

export type Row = {
  number: number
  title: string
  state: ItemState
  user?: Person | null
  created_at: string
  updated_at: string
  labels: Label[]
  comments?: number | null
  html_url: string
}
export type Rows = { items: Row[]; more: boolean; page: number; total?: number }

export type Comment = { id: number; body?: string | null; user?: Person | null; created_at: string; html_url: string }
export type Review = { id: number; body?: string | null; user?: Person | null; state: string; submitted_at?: string | null; html_url: string }
export type LineComment = Comment & { path: string; line?: number | null; original_line?: number | null; diff_hunk?: string | null }

export type Pull = {
  number: number
  title: string
  body?: string | null
  state: string
  draft: boolean
  merged: boolean
  merged_at?: string | null
  mergeable_state?: string | null
  created_at: string
  updated_at: string
  user?: Person | null
  merged_by?: Person | null
  head: { ref: string; sha: string; label?: string | null }
  base: { ref: string; sha: string }
  additions: number
  deletions: number
  changed_files: number
  commits: number
  labels: Label[]
  assignees: Person[]
  requested_reviewers: Person[]
  html_url: string
}
export type PullAnswer = { pull: Pull; comments: Comment[]; reviews: Review[]; line_comments: LineComment[]; truncated: boolean }

export type Issue = {
  number: number
  title: string
  body?: string | null
  state: string
  state_reason?: string | null
  created_at: string
  updated_at: string
  user?: Person | null
  labels: Label[]
  assignees: Person[]
  html_url: string
}
export type IssueAnswer = { issue: Issue; comments: Comment[]; truncated: boolean }

export type ChangedFile = {
  filename: string
  previous_filename?: string | null
  status: string
  additions: number
  deletions: number
  patch?: string | null
}
export type FilesAnswer = { files: ChangedFile[]; truncated: boolean }

export type Commit = { sha: string; message: string; name?: string | null; date?: string | null; user?: Person | null; html_url: string }
export type CommitsAnswer = { commits: Commit[]; truncated?: boolean; more?: boolean; page?: number }

export type Entry = { name: string; path: string; type: 'file' | 'dir' | 'symlink' | 'submodule'; size: number; sha: string }
export type TreeAnswer = { path: string; entries: Entry[] }
export type FileAnswer = { path: string; size?: number; text?: string; binary?: boolean; too_big?: boolean }
export type PathsAnswer = { paths: string[]; truncated: boolean }

/** The lines of code of a commit; `too_big` when the repository is too large to count. */
export type LinesAnswer = {
  sha: string
  lines?: number
  files?: number
  languages?: { name: string; lines: number }[]
  partial?: boolean
  too_big?: boolean
}

export type Repository = {
  full_name: string
  private: boolean
  default_branch: string
  html_url: string
}
export type RepositoryAnswer = {
  repository?: Repository
  problem?: { kind: string; message: string; install_url?: string }
}
export type BranchesAnswer = { branches: { name: string; sha: string; protected: boolean }[]; truncated: boolean }

export const fetchRepository = (project: string) => api.get<RepositoryAnswer>(`/github/projects/${encodeURIComponent(project)}/repository`)
export const fetchBranches = (project: string) => api.get<BranchesAnswer>(`/github/projects/${encodeURIComponent(project)}/branches`)
export const readGitHub = <T,>(project: string, question: GitHubQuestion) =>
  api.post<T>(`/github/projects/${encodeURIComponent(project)}/read`, question)
