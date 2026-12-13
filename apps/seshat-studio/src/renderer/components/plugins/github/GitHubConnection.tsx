// Connecting the person's GitHub account (22.1b): one button that opens their browser, the code to type there, then who is connected. A
// token they made themselves is the other way, folded: it is never needed.
import { useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { ErrorNote, PrimaryAction } from '../panels/formParts'
import { connectGitHubToken, disconnectGitHub, startGitHubSignIn, stopGitHubSignIn, type GitHubAccount, type GitHubCode } from './githubApi'
import { failureText, githubView, minutesLeft } from './githubView'
import { GitHubRepositories } from './GitHubRepositories'
import { openInBrowser } from './openInBrowser'
import { Picture } from './Picture'
import type { GitHubAccountState } from './useGitHubAccount'

const TOKEN_PAGE = 'https://github.com/settings/personal-access-tokens/new'
const AUTHORIZATIONS_PAGE = 'https://github.com/settings/apps/authorizations'

const SECONDARY = 'h-8 rounded-lg border border-[var(--border-soft)] bg-transparent px-3 text-[12px] font-semibold text-[var(--text-secondary)] hover:bg-[var(--surface-muted)] disabled:cursor-not-allowed disabled:opacity-40'
const LINK = 'font-semibold text-[var(--accent-text)] hover:underline'
const NOTE = 'm-0 text-[11.5px] leading-[17px] text-[var(--text-muted)]'

async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    return false
  }
}

export function GitHubConnection({ state }: { state: GitHubAccountState }) {
  const { t } = useTranslation('plugins')
  const [busy, setBusy] = useState<'start' | 'cancel' | 'token' | 'disconnect' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [copied, setCopied] = useState<boolean | null>(null)
  const [browserFailed, setBrowserFailed] = useState(false)
  const [token, setToken] = useState('')
  const view = githubView(state.status, state.error)

  async function run(what: NonNullable<typeof busy>, action: () => Promise<unknown>) {
    if (busy) return
    setBusy(what)
    setError(null)
    try {
      await action()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      await state.reload()
      setBusy(null)
    }
  }

  const connect = () => run('start', async () => {
    setCopied(null)
    setBrowserFailed(false)
    const code = await startGitHubSignIn()
    // Copied before the browser takes the focus: the clipboard needs it.
    setCopied(await copy(code.user_code))
    await state.reload()
    setBrowserFailed(!(await openInBrowser(code.verification_url)))
  })

  const cancel = () => run('cancel', stopGitHubSignIn)

  const useToken = () => run('token', async () => {
    await connectGitHubToken(token.trim())
    setToken('')
  })

  async function disconnect() {
    if (!(await confirmAction(t('plugins.github.confirmDisconnect')))) return
    await run('disconnect', disconnectGitHub)
  }

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-3">
      {view.name === 'loading' && <p className={NOTE}>{t('plugins.github.loading')}</p>}
      {view.name === 'unreachable' && (
        <>
          <ErrorNote message={view.error} />
          <div><button type="button" className={SECONDARY} onClick={() => void state.reload()}>{t('plugins.github.tryAgain')}</button></div>
        </>
      )}
      {view.name === 'signedOut' && (
        <>
          <p className="m-0 text-[12.5px] leading-[19px] text-[var(--text-secondary)]">{t('plugins.github.whatItDoes')}</p>
          {view.failure && <ErrorNote message={failureText(view.failure, t)} />}
          {view.configured && (
            <div>
              <PrimaryAction disabled={busy !== null} onClick={() => void connect()}>
                {busy === 'start' ? t('plugins.github.opening') : t('plugins.github.connect')}
              </PrimaryAction>
            </div>
          )}
          <TokenForm open={!view.configured} token={token} busy={busy} onChange={setToken} onSubmit={() => void useToken()} />
        </>
      )}
      {view.name === 'waiting' && (
        <Waiting code={view.code} copied={copied} browserFailed={browserFailed} busy={busy !== null}
          onCopy={() => void copy(view.code.user_code).then(setCopied)}
          onOpen={() => void openInBrowser(view.code.verification_url).then((opened) => setBrowserFailed(!opened))}
          onCancel={() => void cancel()} />
      )}
      {view.name === 'connected' && (
        <>
          {view.failure && <ErrorNote message={failureText(view.failure, t)} />}
          <Account account={view.account}>
            <button type="button" className={SECONDARY} disabled={busy !== null} onClick={() => void disconnect()}>
              {busy === 'disconnect' ? t('plugins.github.disconnecting') : t('plugins.github.disconnect')}
            </button>
          </Account>
          {view.account.method === 'app' ? (
            // Keyed by the account: another one connected starts from nothing.
            <GitHubRepositories key={view.account.login} onFailure={() => void state.reload()} />
          ) : (
            <p className={NOTE}>{t('plugins.github.access.withToken')}</p>
          )}
          <p className={NOTE}>
            {t('plugins.github.keptHere')}{' '}
            <button type="button" className={LINK} onClick={() => void openInBrowser(AUTHORIZATIONS_PAGE)}>{t('plugins.github.manageOnGithub')}</button>
          </p>
        </>
      )}
      <ErrorNote message={error} />
    </div>
  )
}

function Waiting({ code, copied, browserFailed, busy, onCopy, onOpen, onCancel }: {
  code: GitHubCode
  copied: boolean | null
  browserFailed: boolean
  busy: boolean
  onCopy: () => void
  onOpen: () => void
  onCancel: () => void
}) {
  const { t } = useTranslation('plugins')
  return (
    <div className="grid gap-3" role="status">
      <p className="m-0 text-[12.5px] leading-[19px] text-[var(--text-secondary)]">{t('plugins.github.typeTheCode')}</p>
      <div className="flex flex-wrap items-center gap-2">
        <code className="select-all rounded-lg border border-[var(--border-strong)] bg-[var(--surface-panel)] px-4 py-2 font-mono text-[20px] font-bold tracking-[0.14em] text-[var(--text-primary)]">{code.user_code}</code>
        <button type="button" className={SECONDARY} onClick={onCopy}>{copied ? t('plugins.github.copied') : t('plugins.github.copyCode')}</button>
      </div>
      {copied === false && <p className={NOTE}>{t('plugins.github.copyFailed')}</p>}
      {browserFailed && <ErrorNote message={t('plugins.github.browserFailed', { url: code.verification_url })} />}
      <p className={NOTE}>{t('plugins.github.waiting', { count: minutesLeft(code.expires_at, Date.now()) })}</p>
      <div className="flex flex-wrap gap-2">
        <PrimaryAction onClick={onOpen}>{t('plugins.github.openGithub')}</PrimaryAction>
        <button type="button" className={SECONDARY} disabled={busy} onClick={onCancel}>{t('plugins.github.cancel')}</button>
      </div>
    </div>
  )
}

function Account({ account, children }: { account: GitHubAccount; children: ReactNode }) {
  const { t } = useTranslation('plugins')
  return (
    <div className="flex items-center gap-3 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 py-2.5">
      <Picture url={account.avatar_url} name={account.name || account.login} className="size-9" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13px] font-semibold text-[var(--text-primary)]">{account.name || account.login}</div>
        <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--accent-success)]">
          <span className="size-1.5 shrink-0 rounded-full bg-current" />
          <span className="truncate">
            {t(account.method === 'app' ? 'plugins.github.connectedBrowser' : 'plugins.github.connectedToken', { login: account.login })}
          </span>
        </div>
      </div>
      {children}
    </div>
  )
}

function TokenForm({ open, token, busy, onChange, onSubmit }: {
  open: boolean
  token: string
  busy: string | null
  onChange: (value: string) => void
  onSubmit: () => void
}) {
  const { t } = useTranslation('plugins')
  return (
    <details open={open} className="rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 py-2">
      <summary className="cursor-pointer text-[12px] font-semibold text-[var(--text-secondary)]">{t('plugins.github.useTokenInstead')}</summary>
      <div className="mt-2 grid gap-1.5">
        <div className="flex items-center gap-2">
          <input
            type="password"
            autoComplete="off"
            aria-label={t('plugins.github.tokenLabel')}
            placeholder={t('plugins.github.tokenLabel')}
            value={token}
            onChange={(event) => onChange(event.target.value)}
            onKeyDown={(event) => { if (event.key === 'Enter' && token.trim()) onSubmit() }}
            className="h-8 min-w-0 flex-1 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
          />
          <button type="button" className={SECONDARY} disabled={busy !== null || !token.trim()} onClick={onSubmit}>
            {busy === 'token' ? t('plugins.github.checking') : t('plugins.github.useToken')}
          </button>
        </div>
        <p className={NOTE}>
          {t('plugins.github.tokenNote')}{' '}
          <button type="button" className={LINK} onClick={() => void openInBrowser(TOKEN_PAGE)}>{t('plugins.github.createToken')}</button>
        </p>
      </div>
    </details>
  )
}
