// The GitHub account as the host keeps it (22.1b). The tokens stay in the host: no answer here holds one.
import { api } from '@renderer/api/client'

export type GitHubAccount = {
  login: string
  name?: string
  avatar_url?: string
  /** Through the app (the browser), or with a token the person made. */
  method: 'app' | 'token'
}

export type GitHubAgentAccess = 'off' | 'read_only'

/** A sign-in through the browser: waiting for the person to type the code on GitHub, or ended without an account. */
export type GitHubSignIn =
  | { status: 'pending'; user_code: string; verification_url: string; expires_at: number }
  | { status: 'failed'; kind: string; error: string }

export type GitHubStatus = {
  /** Whether this program has a GitHub App to sign in with; without one, only a token connects. */
  configured: boolean
  account: GitHubAccount | null
  /** What the agent may do with the account. */
  agent: GitHubAgentAccess
  sign_in: GitHubSignIn | null
}

export type GitHubCode = Extract<GitHubSignIn, { status: 'pending' }>

export const fetchGitHubStatus = () => api.get<GitHubStatus>('/github/account')

/** Asks for a code; the host then waits for GitHub by itself. */
export const startGitHubSignIn = () => api.post<GitHubCode>('/github/sign-in')

export const stopGitHubSignIn = () => api.delete<void>('/github/sign-in')

export const connectGitHubToken = (token: string) => api.put<GitHubAccount>('/github/token', { token })

export const disconnectGitHub = () => api.delete<void>('/github/account')

export const setGitHubAgent = (access: GitHubAgentAccess) => api.put<void>('/github/agent', { access })

/** The app installed on one account, and what the connected person reaches through it. */
export type GitHubInstallation = {
  id: number
  account: string
  organization: boolean
  avatar_url?: string
  all_repositories: boolean
  suspended: boolean
  /** GitHub's page where repositories are added to it or removed. */
  manage_url: string
  repositories: { full_name: string; private: boolean }[]
  truncated: boolean
  /** Why GitHub would not list its repositories. */
  problem?: string
}

/** Whether a project's repository is reached, and GitHub's page where access is given when it is not. */
export type GitHubProjectAccess = {
  project: string
  name: string
  repository: string
  reachable: boolean
  grant_url?: string
}

export type GitHubInstallations = {
  /** False for an account connected with a token: it has no installation. */
  app: boolean
  install_url?: string
  installations: GitHubInstallation[]
  truncated: boolean
  projects: GitHubProjectAccess[]
}

export const fetchGitHubInstallations = () => api.get<GitHubInstallations>('/github/installations')
