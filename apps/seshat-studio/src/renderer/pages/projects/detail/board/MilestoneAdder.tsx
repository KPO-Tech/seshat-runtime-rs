import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { Plus } from '../../icons'

/** A "+" that turns into a field for the title of a new milestone: Enter or leaving it adds, Escape gives up. */
export function MilestoneAdder({ onAdd }: { onAdd: (title: string) => void }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const [writing, setWriting] = useState(false)
  const [title, setTitle] = useState('')

  const submit = () => {
    const wanted = title.trim()
    setTitle('')
    setWriting(false)
    if (wanted) onAdd(wanted)
  }

  if (writing) {
    return (
      <input
        autoFocus
        value={title}
        placeholder={t(key('milestoneTitle'))}
        aria-label={t(key('milestoneTitle'))}
        onChange={(event) => setTitle(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && !event.nativeEvent.isComposing) submit()
          if (event.key === 'Escape') {
            setTitle('')
            setWriting(false)
          }
        }}
        onBlur={submit}
        className="h-7 w-[240px] rounded-full border border-[var(--accent-primary)] bg-[var(--surface-root)] px-3 text-[12.5px] text-[var(--text-primary)] outline-none"
      />
    )
  }
  return (
    <Tooltip label={t(key('addMilestone'))} side="bottom">
      <button
        type="button"
        onClick={() => setWriting(true)}
        aria-label={t(key('addMilestone'))}
        className="flex size-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
      >
        <Plus size={14} />
      </button>
    </Tooltip>
  )
}
