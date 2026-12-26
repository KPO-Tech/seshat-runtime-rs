import { useTranslation } from 'react-i18next'

const colors = {
  created: 'bg-[var(--accent-success)]',
  modified: 'bg-[var(--accent-warning)]',
  deleted: 'bg-[var(--accent-danger)]',
}

/** What happened to a file, as a coloured dot; the word is in its tooltip and its accessible name. */
export function FileStatusMark({ status }: { status: keyof typeof colors }) {
  const { t } = useTranslation('chat')
  const word = t(`chat.messages.changedFiles.${status}`)
  return <span role="img" aria-label={word} title={word} className={`size-[7px] shrink-0 rounded-full ${colors[status]}`} />
}
