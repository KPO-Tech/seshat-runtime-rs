import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ApiError } from '@renderer/api/client'
import { findStoredProject, projectIdForPath } from '@renderer/lib/projects'
import { useProjectsStore } from '@renderer/stores/projects'
import { WindowCloseIcon } from '@renderer/components/ui/WindowControlIcon'
import { fetchProjectFolder, folderNotice, prepareProjectFolder, repairProjectFolder, undoProjectRepair, type ProjectFolder } from './projectFolder'

type Props = {
  /** The host's id of the project. */
  projectId: string
  /** A new value reads the folder again. */
  refreshKey?: string | number
  /** On the project's page: also say that the folder was repaired, with its undo, and why it could not be checked. */
  detailed?: boolean
}

const buttonClass =
  'shrink-0 cursor-pointer rounded-md border-0 bg-[var(--accent-primary)] px-3 py-1.5 text-[12px] font-semibold text-white hover:opacity-90 disabled:cursor-default disabled:opacity-50'
/** How often a folder being prepared is read again. A preparation shorter than this is never spoken of. */
const AGAIN_MS = 1500

/** The notices the person closed in a conversation, until the app is restarted. A new reason is a new notice. */
const closed = new Set<string>()

const quietButtonClass =
  'shrink-0 cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-3 py-1.5 text-[12px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-50'

/** Why commands cannot run in a project's folder, and what can be done about it (23.1). Draws nothing when they can. */
export function SandboxFolderNotice({ projectId, refreshKey = 0, detailed = false }: Props) {
  const { t } = useTranslation('config')
  // Kept with the project it describes: another project never shows this one's state.
  const [read, setRead] = useState<{ projectId: string; folder: ProjectFolder | null; failure: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const [said, setSaid] = useState('')
  const [, setClosures] = useState(0)
  // Counted so that the folder is read again, and followed while it is prepared, after a repair or its undo.
  const [repairs, setRepairs] = useState(0)

  // Opening the project prepares its folder, so that the first command does not wait; read again until it is done.
  useEffect(() => {
    let live = true
    let timer: number | undefined
    const take = (first: boolean) => (folder: ProjectFolder) => {
      if (!live) return
      // A preparation just asked for may be over in an instant: it is spoken of from the next reading on.
      setRead({ projectId, folder: first ? { ...folder, preparing: false } : folder, failure: '' })
      if (folder.preparing) timer = window.setTimeout(() => void fetchProjectFolder(projectId).then(take(false)).catch(() => {}), AGAIN_MS)
    }
    prepareProjectFolder(projectId)
      .then(take(true))
      .catch((err: unknown) => live && setRead({ projectId, folder: null, failure: err instanceof Error ? err.message : String(err) }))
    return () => {
      live = false
      window.clearTimeout(timer)
    }
  }, [projectId, refreshKey, repairs])

  const current = read?.projectId === projectId ? read : null
  const notice = folderNotice(current?.folder ?? null, detailed)

  async function act(call: (id: string) => Promise<ProjectFolder>) {
    setBusy(true)
    setSaid('')
    try {
      const folder = await call(projectId)
      setRead({ projectId, folder, failure: '' })
      setRepairs((done) => done + 1)
    } catch (err) {
      const declined = err instanceof ApiError && err.status === 409
      setSaid(declined ? t('sandboxFolder.declined') : err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  if (detailed && current?.failure) {
    return <p className="m-0 text-[12px] text-[var(--text-muted)]">{t('sandboxFolder.checkFailed', { message: current.failure })}</p>
  }
  if (!notice) return null

  const [title, text] =
    notice.kind === 'repair'
      ? [t('sandboxFolder.cannotRunTitle'), t('sandboxFolder.needsRepairText')]
      : notice.kind === 'refused'
        ? [t('sandboxFolder.cannotRunTitle'), t('sandboxFolder.refusedText', { reason: notice.reason.replace(/[.]$/, '') })]
        : notice.kind === 'preparing'
          ? [t('sandboxFolder.preparingTitle'), t('sandboxFolder.preparingText')]
          : [t('sandboxFolder.repairedTitle'), t('sandboxFolder.repairedText')]

  // The project's own page keeps saying it: it is where the folder is looked after.
  const key = `${projectId}\n${title}\n${text}`
  if (!detailed && closed.has(key)) return null

  return (
    <section
      role={notice.kind === 'repaired' ? undefined : notice.kind === 'preparing' ? 'status' : 'alert'}
      className="flex items-start gap-3 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 py-3"
    >
      {notice.kind === 'preparing' && <span className="mt-0.5 size-3.5 shrink-0 animate-spin rounded-full border-2 border-[var(--border-strong)] border-t-[var(--accent-primary)]" />}
      <div className="min-w-0 flex-1">
        <h3 className="m-0 text-[12.5px] font-semibold text-[var(--text-primary)]">{title}</h3>
        <p className="m-0 mt-1 text-[12px] leading-[1.55] text-[var(--text-muted)]">{text}</p>
        {said && <p className="m-0 mt-1 text-[12px] text-app-error">{said}</p>}
      </div>
      {notice.kind === 'repair' && (
        <button type="button" className={buttonClass} disabled={busy} onClick={() => void act(repairProjectFolder)}>
          {busy ? t('sandboxFolder.repairing') : t('sandboxFolder.repair')}
        </button>
      )}
      {notice.kind === 'repaired' && (
        <button type="button" className={quietButtonClass} disabled={busy} onClick={() => void act(undoProjectRepair)}>
          {busy ? t('sandboxFolder.undoing') : t('sandboxFolder.undo')}
        </button>
      )}
      {!detailed && (
        <button
          type="button"
          className="-mr-1 -mt-0.5 flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
          aria-label={t('sandboxFolder.close')}
          title={t('sandboxFolder.close')}
          onClick={() => {
            closed.add(key)
            setClosures((count) => count + 1)
          }}
        >
          <WindowCloseIcon />
        </button>
      )}
    </section>
  )
}

/** The notice for the project of a conversation, found by its folder; nothing outside a project. */
export function ConversationFolderNotice({ projectPath, refreshKey }: { projectPath: string; refreshKey: string }) {
  const projects = useProjectsStore((state) => state.projects)
  const loaded = useProjectsStore((state) => state.loaded)
  const load = useProjectsStore((state) => state.load)
  useEffect(() => {
    if (!loaded) void load().catch(() => {})
  }, [loaded, load])
  const project = findStoredProject(projects, projectIdForPath(projectPath))
  if (!project) return null
  return (
    <div className="mx-auto w-full max-w-[880px] px-4 pb-2 empty:hidden">
      <SandboxFolderNotice projectId={project.id} refreshKey={refreshKey} />
    </div>
  )
}
