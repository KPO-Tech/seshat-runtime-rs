import { describe, expect, it } from 'vitest'
import { englishT } from '@renderer/i18n/testing'
import type { LocalConnector } from '../api/localConnectorsApi'
import type { GitHubInstallation, GitHubStatus } from './githubApi'
import { agentView, failureText, githubView, installationSummary, minutesLeft, reachOf } from './githubView'

const account = { login: 'octo', method: 'app' as const }
const code = { status: 'pending' as const, user_code: 'WDJB-MJHT', verification_url: 'https://github.com/login/device', expires_at: 900 }
const failed = { status: 'failed' as const, kind: 'sign_in', error: 'the code expired before it was typed: connect again' }
const status = (change: Partial<GitHubStatus> = {}): GitHubStatus => ({ configured: true, account: null, agent: 'read_only', sign_in: null, ...change })

describe('githubView', () => {
  it('loads, then says the host cannot be reached only when nothing was ever answered', () => {
    expect(githubView(null, null)).toEqual({ name: 'loading' })
    expect(githubView(null, 'Failed to fetch')).toEqual({ name: 'unreachable', error: 'Failed to fetch' })
    expect(githubView(status(), 'Failed to fetch').name).toBe('signedOut')
  })

  it('offers to connect, and keeps why the last sign-in failed', () => {
    expect(githubView(status(), null)).toEqual({ name: 'signedOut', configured: true, failure: null })
    expect(githubView(status({ configured: false, sign_in: failed }), null)).toEqual({
      name: 'signedOut',
      configured: false,
      failure: { kind: 'sign_in', error: failed.error }
    })
  })

  it('shows the code being waited for, even over an account connected with a token', () => {
    expect(githubView(status({ sign_in: code }), null)).toEqual({ name: 'waiting', code })
    expect(githubView(status({ account: { ...account, method: 'token' }, sign_in: code }), null).name).toBe('waiting')
  })

  it('shows the account once connected', () => {
    expect(githubView(status({ account }), null)).toEqual({ name: 'connected', account, failure: null })
    expect(githubView(status({ account, sign_in: failed }), null)).toMatchObject({ name: 'connected', failure: { kind: 'sign_in' } })
  })
})

describe('what the panel writes', () => {
  it('says a failure in words, with the host’s own after them', async () => {
    const t = await englishT()
    expect(failureText({ kind: 'sign_in', error: 'why' }, t)).toBe('The sign-in did not finish. (why)')
    expect(failureText({ kind: 'something_new', error: 'why' }, t)).toBe('GitHub could not be connected. (why)')
  })

  it('counts the minutes a code still works', () => {
    expect(minutesLeft(900, 0)).toBe(15)
    expect(minutesLeft(900, 899_000)).toBe(1)
    expect(minutesLeft(900, 2_000_000)).toBe(0)
  })
})

const installation = (change: Partial<GitHubInstallation> = {}): GitHubInstallation => ({
  id: 1, account: 'octo', organization: false, all_repositories: false, suspended: false, manage_url: 'https://github.com/x',
  repositories: [{ full_name: 'octo/site', private: true }], truncated: false, ...change
})

describe('installations', () => {
  it('says what each reaches', async () => {
    const t = await englishT()
    expect(installationSummary(installation(), t)).toBe('1 repository')
    expect(installationSummary(installation({ repositories: [] }), t)).toBe('0 repositories')
    expect(installationSummary(installation({ truncated: true }), t)).toBe('More than 1 repository')
    expect(installationSummary(installation({ all_repositories: true }), t)).toBe('All repositories')
    expect(installationSummary(installation({ suspended: true, all_repositories: true }), t)).toBe('Suspended on GitHub')
    expect(installationSummary(installation({ problem: 'SAML enforcement' }), t)).toBe('GitHub would not list its repositories')
  })

  it('tells a change of what is reached from a reading that changed nothing', () => {
    const data = (installations: GitHubInstallation[]) => ({ app: true, installations, truncated: false, projects: [] })
    const before = reachOf(data([installation()]))
    expect(reachOf(data([installation({ avatar_url: 'https://elsewhere' })]))).toBe(before)
    expect(reachOf(data([]))).not.toBe(before)
    expect(reachOf(data([installation({ repositories: [] })]))).not.toBe(before)
    expect(reachOf(data([installation({ suspended: true })]))).not.toBe(before)
  })
})

describe('what the agent has', () => {
  const connector = (change: Partial<LocalConnector> = {}): LocalConnector => ({
    kind: 'github', label: 'GitHub', description: '', category: '', credential_label: '', status: 'connected', tools: [{ name: 'get_me' }], account: true, ...change
  })

  it('shows nothing without an account, except a key typed before that still serves', () => {
    expect(agentView(null, connector())).toEqual({ name: 'none' })
    expect(agentView(status(), connector({ account: undefined, status: 'disconnected' }))).toEqual({ name: 'none' })
    expect(agentView(status(), connector({ account: undefined }))).toEqual({ name: 'oldKey' })
  })

  it('follows the switch, then what the server of the account gives', () => {
    expect(agentView(status({ account, agent: 'off' }), connector({ status: 'disconnected' }))).toEqual({ name: 'off' })
    // A key's connector read before the account was connected is not what the account gives.
    expect(agentView(status({ account }), connector({ account: undefined }))).toEqual({ name: 'starting' })
    expect(agentView(status({ account }), connector({ status: 'disconnected' }))).toEqual({ name: 'starting' })
    expect(agentView(status({ account }), connector({ status: 'error', last_error: 'refused' }))).toEqual({ name: 'failed', why: 'refused' })
    expect(agentView(status({ account }), connector())).toEqual({ name: 'ready', tools: [{ name: 'get_me' }] })
  })
})
