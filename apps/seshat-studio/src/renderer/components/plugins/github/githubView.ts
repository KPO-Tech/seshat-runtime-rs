// What the GitHub panel shows, worked out from the host's answer: no React here, so the tests read it as it is.
import type { TFunction } from 'i18next'
import type { LocalConnector } from '../api/localConnectorsApi'
import type { GitHubAccount, GitHubCode, GitHubInstallation, GitHubInstallations, GitHubStatus } from './githubApi'

export type GitHubFailure = { kind: string; error: string }

export type GitHubView =
  | { name: 'loading' }
  | { name: 'unreachable'; error: string }
  | { name: 'signedOut'; configured: boolean; failure: GitHubFailure | null }
  | { name: 'waiting'; code: GitHubCode }
  | { name: 'connected'; account: GitHubAccount; failure: GitHubFailure | null }

/**
 * The view for what the host last answered. A code being waited for is shown first (a person connected with a token may be signing in
 * through the browser to replace it); a failed refresh keeps what was shown, so `error` counts only when nothing was ever answered.
 */
export function githubView(status: GitHubStatus | null, error: string | null): GitHubView {
  if (!status) return error ? { name: 'unreachable', error } : { name: 'loading' }
  const signIn = status.sign_in
  if (signIn?.status === 'pending') return { name: 'waiting', code: signIn }
  const failure = signIn?.status === 'failed' ? { kind: signIn.kind, error: signIn.error } : null
  if (status.account) return { name: 'connected', account: status.account, failure }
  return { name: 'signedOut', configured: status.configured, failure }
}

const FAILURES: Record<string, string> = {
  sign_in: 'plugins:plugins.github.failures.signIn',
  token_refused: 'plugins:plugins.github.failures.tokenRefused',
  network: 'plugins:plugins.github.failures.network',
  blocked: 'plugins:plugins.github.failures.blocked',
  rate_limited: 'plugins:plugins.github.failures.rateLimited',
  storage: 'plugins:plugins.github.failures.storage'
}

/** A failed sign-in in the person's language, the host's own words after it. */
export function failureText(failure: GitHubFailure, t: TFunction): string {
  const key = FAILURES[failure.kind] ?? 'plugins:plugins.github.failures.other'
  return `${t(key)} (${failure.error})`
}

/** The minutes a code still works, never less than 0; `now` in milliseconds, as `Date.now()`. */
export function minutesLeft(expiresAt: number, now: number): number {
  return Math.max(0, Math.ceil((expiresAt - now / 1000) / 60))
}

/** What an installation reaches, in a few words. */
export function installationSummary(installation: GitHubInstallation, t: TFunction): string {
  if (installation.suspended) return t('plugins:plugins.github.access.suspended')
  if (installation.problem) return t('plugins:plugins.github.access.unreadable')
  if (installation.all_repositories) return t('plugins:plugins.github.access.all')
  const count = installation.repositories.length
  return t(installation.truncated ? 'plugins:plugins.github.access.moreThan' : 'plugins:plugins.github.access.count', { count })
}

/** What is reached, as one text: two readings that give the same text changed nothing. */
export function reachOf(data: GitHubInstallations): string {
  return JSON.stringify(
    data.installations.map((installation) => [
      installation.id,
      installation.all_repositories,
      installation.suspended,
      installation.repositories.map((repository) => repository.full_name)
    ])
  )
}

export type GitHubAgentView =
  | { name: 'none' }
  | { name: 'oldKey' }
  | { name: 'off' }
  | { name: 'starting' }
  | { name: 'failed'; why: string }
  | { name: 'ready'; tools: LocalConnector['tools'] }

/**
 * What the agent has of GitHub: nothing to show with no account (unless a key typed before still serves), off, or what the account's
 * server gives. While the connector read last does not yet say the account serves it, it is starting.
 */
export function agentView(status: GitHubStatus | null, connector: LocalConnector): GitHubAgentView {
  if (!status) return { name: 'none' }
  if (!status.account) return !connector.account && connector.status !== 'disconnected' ? { name: 'oldKey' } : { name: 'none' }
  if (status.agent === 'off') return { name: 'off' }
  if (!connector.account || connector.status === 'disconnected') return { name: 'starting' }
  if (connector.status === 'error') return { name: 'failed', why: connector.last_error ?? '' }
  return { name: 'ready', tools: connector.tools }
}
