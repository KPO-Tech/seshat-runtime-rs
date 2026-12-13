// What Git says of a conversation's folder, as one icon on the panel's top line (25.2): compared with the last commit,
// with how many files differ; not followed; or not read. The words are in its bubble. For a project not followed, the
// icon is a button that proposes to follow it (25.5).
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { FollowProject } from '@renderer/components/projects/FollowProject'
import { GitBranchIcon } from '@renderer/components/ui/GitBranchIcon'
import type { FolderChanges } from '@renderer/lib/folderChanges'

type Props = {
  changes: FolderChanges | null
  error: string | null
  /** The project of the conversation; none for one outside a project. */
  projectId?: string
  /** The project was given a repository. */
  onFollowed: () => void
  /** A request to the agent to prepare one, to put in the conversation's input. */
  onAsk: (request: string) => void
}

export function GitState({ changes, error, projectId, onFollowed, onAsk }: Props) {
  const { t } = useTranslation('files')
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLSpanElement>(null)
  const offered = !error && changes?.state === 'no_repository' && projectId !== undefined

  useEffect(() => {
    if (!open) return
    const away = (event: MouseEvent) => !root.current?.contains(event.target as Node) && setOpen(false)
    const escape = (event: KeyboardEvent) => event.key === 'Escape' && setOpen(false)
    document.addEventListener('mousedown', away)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('mousedown', away)
      document.removeEventListener('keydown', escape)
    }
  }, [open])

  if (!changes && !error) return null
  const count = changes?.files.length ?? 0
  const followed = !error && changes?.state === 'repository'
  const said = error
    ? t('git.unread', { reason: error })
    : changes?.state === 'repository'
      ? [t('git.changed', { count }), ...(changes.truncated ? [t('git.truncated')] : [])].join('\n')
      : t(changes?.state === 'no_git' ? 'git.noGit' : 'git.noRepository')
  const colour = error ? 'text-[var(--accent-warning)]' : followed ? 'text-app-text-secondary' : 'text-app-text-muted'

  const icon = (
    <>
      <span className={`relative flex ${followed || error ? '' : 'opacity-60'}`}>
        <GitBranchIcon size={13} />
        {/* Struck: nothing is followed here. */}
        {!followed && !error && <span aria-hidden className="absolute left-[-1px] top-1/2 h-px w-[15px] -rotate-45 bg-current" />}
      </span>
      {followed && count > 0 && <span className="font-mono">{changes?.truncated ? `${count}+` : count}</span>}
    </>
  )

  return (
    <span ref={root} className="relative flex shrink-0 items-center">
      {offered ? (
        <button type="button" aria-label={said} title={said} aria-expanded={open} onClick={() => setOpen(!open)} className={`flex size-6 cursor-pointer items-center justify-center rounded-[6px] border-0 bg-transparent hover:bg-[var(--surface-hover)] ${colour}`}>
          {icon}
        </button>
      ) : (
        <span role="img" aria-label={said} title={said} className={`flex items-center gap-1 text-[11px] ${colour}`}>
          {icon}
        </span>
      )}
      {offered && open && projectId && (
        <div className="absolute left-0 top-[calc(100%+6px)] z-20 w-[270px] rounded-[10px] border border-app-border-subtle bg-[var(--surface-panel)] p-3 shadow-[var(--shadow-medium)]">
          <FollowProject projectId={projectId} onFollowed={() => { setOpen(false); onFollowed() }} onAsk={(request) => { setOpen(false); onAsk(request) }} />
        </div>
      )}
    </span>
  )
}
