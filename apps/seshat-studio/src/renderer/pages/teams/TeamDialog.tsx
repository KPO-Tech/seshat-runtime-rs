import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'
import { useProjectsStore } from '@renderer/stores/projects'
import type { Team } from '@renderer/lib/teams'
import { FolderPlus } from '@renderer/pages/projects/icons'

const FIELD =
  'w-full rounded-lg border border-app-border-subtle font-normal bg-[var(--surface-root)] px-3 py-2 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]'

type Props = {
  /** The team to change; none to make a new one. */
  team?: Team
  /** Saves it (the page picks the id of a new team); throws the host's refusal, which the dialog says. */
  onSave: (details: { name: string; description: string; project: string | null }) => Promise<unknown>
  onClose: () => void
}

/**
 * A window of its own over the page, to make a team or change one: its name, what it is for, and the project it works in, if
 * any. A project may be made on the spot from a folder; a team of no project is allowed (each member may have its own place).
 */
export function TeamDialog({ team, onSave, onClose }: Props) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.teams.${name}`
  const projects = useProjectsStore((state) => state.projects)
  const loadProjects = useProjectsStore((state) => state.load)
  const addProject = useProjectsStore((state) => state.add)
  const [name, setName] = useState(team?.name ?? '')
  const [description, setDescription] = useState(team?.description ?? '')
  const [project, setProject] = useState<string>(team?.project ?? '')
  const [problem, setProblem] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    void loadProjects().catch(() => {})
  }, [loadProjects])
  useEffect(() => {
    const escape = (event: KeyboardEvent) => event.key === 'Escape' && onClose()
    document.addEventListener('keydown', escape)
    return () => document.removeEventListener('keydown', escape)
  }, [onClose])

  const open = projects.filter((candidate) => !candidate.archived || candidate.id === project)

  async function newProject() {
    const result = await native?.dialog?.openDirectory?.()
    if (!result || result.canceled || !result.filePaths?.length) return
    try {
      setProject((await addProject(result.filePaths[0])).id)
    } catch (err) {
      setProblem(err instanceof Error ? err.message : String(err))
    }
  }

  async function submit() {
    setBusy(true)
    setProblem(null)
    try {
      await onSave({ name, description, project: project || null })
      onClose()
    } catch (err) {
      setProblem(err instanceof Error ? err.message : String(err))
      setBusy(false)
    }
  }

  return (
    <div className="fixed inset-0 z-[1500] flex items-center justify-center bg-[rgba(0,0,0,0.45)] px-6" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <form
        role="dialog"
        aria-modal="true"
        aria-label={t(key(team ? 'editTeam' : 'newTeam'))}
        onSubmit={(event) => {
          event.preventDefault()
          if (name.trim() && !busy) void submit()
        }}
        className="w-full max-w-[480px] rounded-2xl border border-app-border-subtle bg-[var(--surface-panel)] p-5 shadow-[var(--shadow-medium)]"
        style={{ animation: 'slide-up 220ms cubic-bezier(0.22, 1, 0.36, 1) both' }}
      >
        <h2 className="m-0 text-[17px] font-medium text-[var(--text-primary)]">{t(key(team ? 'editTeam' : 'newTeam'))}</h2>

        <label className="mt-4 block text-[12px] font-medium text-[var(--text-secondary)]">
          {t(key('name'))}
          <input value={name} onChange={(event) => setName(event.target.value)} autoFocus className={`${FIELD} mt-1`} />
        </label>
        <label className="mt-3 block text-[12px] font-medium text-[var(--text-secondary)]">
          {t(key('description'))}
          <textarea value={description} onChange={(event) => setDescription(event.target.value)} rows={3} className={`${FIELD} mt-1 resize-y`} />
        </label>
        <div className="mt-3 text-[12px] font-medium text-[var(--text-secondary)]">
          {t(key('project'))}
          <div className="mt-1 flex items-center gap-2">
            <select value={project} onChange={(event) => setProject(event.target.value)} className={`${FIELD} min-w-0 flex-1`} aria-label={t(key('project'))}>
              <option value="">{t(key('noProject'))}</option>
              {open.map((candidate) => (
                <option key={candidate.id} value={candidate.id}>
                  {candidate.name}
                </option>
              ))}
            </select>
            <button
              type="button"
              onClick={() => void newProject()}
              title={t(key('newProject'))}
              aria-label={t(key('newProject'))}
              className="flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-app-border-subtle bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
            >
              <FolderPlus size={15} />
            </button>
          </div>
          <p className="m-0 mt-1 text-[11.5px] font-normal text-[var(--text-muted)]">{t(key(project ? 'projectHint' : 'noProjectHint'))}</p>
        </div>

        {problem && <p className="m-0 mt-3 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
        <div className="mt-5 flex justify-end gap-2">
          <button type="button" onClick={onClose} className="h-9 cursor-pointer rounded-lg border border-app-border-subtle bg-transparent px-4 text-[13px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
            {t(key('cancel'))}
          </button>
          <button type="submit" disabled={busy || !name.trim()} className="h-9 cursor-pointer rounded-lg border-0 bg-[var(--accent-primary)] px-4 text-[13px] font-semibold text-app-on-primary hover:opacity-90 disabled:cursor-default disabled:opacity-50">
            {t(key(team ? 'save' : 'create'))}
          </button>
        </div>
      </form>
    </div>
  )
}
