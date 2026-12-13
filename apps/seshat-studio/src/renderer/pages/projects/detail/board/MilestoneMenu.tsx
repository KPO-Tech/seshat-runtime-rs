import { useTranslation } from 'react-i18next'
import { Dropdown, type DropdownItem } from '@renderer/components/ui/Dropdown'
import { Delete, MoreOne } from '../../icons'

type Props = {
  onEdit: () => void
  onDelete: () => void
}

/** The menu of a milestone on the first level (26.13): change it or delete it without opening its columns. */
export function MilestoneMenu({ onEdit, onDelete }: Props) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const items: DropdownItem[] = [
    { id: 'edit', label: t(key('editMilestone')), onSelect: onEdit },
    { id: 'delete', label: t(key('deleteMilestone')), danger: true, icon: <Delete size={13} />, onSelect: onDelete },
  ]
  return (
    <Dropdown
      label={t(key('milestoneMenu'))}
      items={items}
      trigger={({ open, toggle }) => (
        <button
          type="button"
          onClick={toggle}
          aria-expanded={open}
          aria-label={t(key('milestoneMenu'))}
          className="flex size-6 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
        >
          <MoreOne size={14} />
        </button>
      )}
    />
  )
}
