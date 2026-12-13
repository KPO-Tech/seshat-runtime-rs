import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useWorkflowRuns } from '@renderer/stores/workflowRuns'

// The workflow a message starts (14.20e1): none, a plain turn, by default; with one, sending starts a run whose steps the
// host takes in order. Offered in a project's conversation only: a run needs the project's files, checks and git.

export function WorkflowPicker({ sessionId }: { sessionId: string }) {
  const { t } = useTranslation('chat')
  const workflows = useWorkflowRuns((s) => s.workflows)
  const chosen = useWorkflowRuns((s) => s.chosen[sessionId] ?? null)
  const choose = useWorkflowRuns((s) => s.choose)
  const loadWorkflows = useWorkflowRuns((s) => s.loadWorkflows)
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)

  useEffect(() => {
    void loadWorkflows()
  }, [loadWorkflows])

  useEffect(() => {
    if (!open) return
    const close = (event: MouseEvent) => {
      if (!ref.current?.contains(event.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', close)
    return () => document.removeEventListener('mousedown', close)
  }, [open])

  if (workflows.length === 0) return null
  const current = workflows.find((w) => w.id === chosen)
  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
        className={`flex cursor-pointer items-center gap-1 rounded-md border-0 bg-transparent px-1.5 py-0.5 text-[11px] hover:bg-[var(--surface-hover)] ${current ? 'font-semibold text-[var(--accent-text)]' : 'text-app-text-muted'}`}
        title={current?.description ?? t('chat.workflow.pickerHint')}
      >
        <span>{t('chat.workflow.label')}</span>
        <span>{current?.name ?? t('chat.workflow.none')}</span>
        <span aria-hidden>▾</span>
      </button>
      {open && (
        <ul
          role="listbox"
          className="absolute bottom-full left-0 z-20 mb-1 m-0 w-72 list-none rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1 shadow-lg"
        >
          {[{ id: null as string | null, name: t('chat.workflow.none'), description: t('chat.workflow.noneHint') }, ...workflows].map((workflow) => (
            <li key={workflow.id ?? 'none'}>
              <button
                type="button"
                role="option"
                aria-selected={workflow.id === chosen}
                onClick={() => {
                  choose(sessionId, workflow.id)
                  setOpen(false)
                }}
                className={`flex w-full cursor-pointer flex-col items-start gap-0.5 rounded-md border-0 px-2 py-1.5 text-left hover:bg-[var(--surface-hover)] ${workflow.id === chosen ? 'bg-[var(--surface-hover)]' : 'bg-transparent'}`}
              >
                <span className="text-[12px] font-semibold text-[var(--text-primary)]">{workflow.name}</span>
                <span className="text-[11px] leading-snug text-app-text-muted">{workflow.description}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
