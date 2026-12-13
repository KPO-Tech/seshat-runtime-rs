// Choosing a branch (22.3b): the repository's default and the project's own are marked, and a cut list is said.
import { Branch } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { SearchSelect } from '@renderer/components/ui/SearchSelect'
import type { Branches } from './panelView'

type Props = {
  /** What the choice is for. */
  label: string
  value: string
  branches: Branches
  onChoose: (branch: string) => void
  /** A first choice that is no branch, such as "no comparison"; its value is empty. */
  nothing?: string
  /** A branch left out of the list. */
  without?: string
}

export function BranchPicker({ label, value, branches, onChoose, nothing, without }: Props) {
  const { t } = useTranslation('github')
  const tags = (name: string) => [
    ...(name === branches.fallback ? [t('pick.default')] : []),
    ...(name === branches.local ? [t('pick.project')] : []),
  ]
  // The one in use is listed even when GitHub's list does not reach it.
  const names = [...new Set([...(value ? [value] : []), ...branches.names])].filter((name) => name !== without)
  return (
    <SearchSelect
      label={label}
      value={value}
      fallback={value || nothing}
      choices={[...(nothing ? [{ id: '', label: nothing }] : []), ...names.map((name) => ({ id: name, label: name, tags: tags(name) }))]}
      onChoose={onChoose}
      search={t('pick.search')}
      none={t('pick.none')}
      note={branches.truncated ? t('pick.truncated', { count: branches.names.length }) : undefined}
      icon={<Branch size={12} />}
    />
  )
}
