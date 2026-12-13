// Following a project's changes with Git (25.5). An empty project is given a repository on a click (it is at once
// when added); for one with files the agent is asked to propose it, by a request the person reads and sends. Nothing
// for a project already followed.
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'

/** The host's `/projects/{id}/follow`. */
export type Following =
  | { state: 'followed' }
  | { state: 'empty' }
  | { state: 'unfollowed' }
  | { state: 'refused'; reason: 'no_git' | 'home' | 'drive_root' | 'system' | 'kept_out' }

type Props = {
  projectId: string
  /** The project was given a repository. */
  onFollowed?: () => void
  /** The request to the agent, to put in an input for the person to send. */
  onAsk: (request: string) => void
}

export function FollowProject({ projectId, onFollowed, onAsk }: Props) {
  const { t } = useTranslation('files')
  const [found, setFound] = useState<Following | null>(null)
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const route = `/projects/${encodeURIComponent(projectId)}/follow`

  useEffect(() => {
    let current = true
    setFound(null)
    setFailure(null)
    api.get<Following>(route)
      .then((answer) => current && setFound(answer))
      // A project the host does not list has nothing to follow.
      .catch((error: unknown) => current && setFailure(error instanceof Error && !error.message.includes('not found') ? error.message : null))
    return () => {
      current = false
    }
  }, [route])

  function follow() {
    setBusy(true)
    setFailure(null)
    api.post<Following>(route, {})
      .then((answer) => {
        setFound(answer)
        if (answer.state === 'followed') onFollowed?.()
      })
      .catch((error: unknown) => setFailure(error instanceof Error ? error.message : String(error)))
      .finally(() => setBusy(false))
  }

  const words = 'm-0 text-[11.5px] leading-[1.5] text-[var(--text-muted)]'
  if (failure && !found) return <p className={words} role="alert">{failure}</p>
  if (!found) return <p className={words} role="status">{t('follow.looking')}</p>
  if (found.state === 'followed') return null
  if (found.state === 'refused') return <p className={words}>{t(`follow.refused.${found.reason}`)}</p>

  const empty = found.state === 'empty'
  return (
    <div className="grid gap-1.5">
      <p className="m-0 text-[12px] font-semibold text-[var(--text-primary)]">{t('follow.title')}</p>
      <p className={words}>{t(empty ? 'follow.empty' : 'follow.unfollowed')}</p>
      {failure && <p className="m-0 text-[11.5px] text-[var(--accent-danger)]" role="alert">{failure}</p>}
      <button type="button" disabled={busy} onClick={empty ? follow : () => onAsk(t('follow.request'))} className="justify-self-start rounded-[8px] border-0 bg-[var(--accent-primary)] px-3 py-1 text-[12px] font-medium text-app-on-primary enabled:cursor-pointer enabled:hover:opacity-90 disabled:opacity-60">
        {busy ? t('follow.making') : t(empty ? 'follow.button' : 'follow.ask')}
      </button>
    </div>
  )
}
