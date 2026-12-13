import { useTranslation } from 'react-i18next'
import { Robot } from '@icon-park/react'
import { Tooltip } from '@renderer/components/ui/Tooltip'

/** The mark of what an agent added (26.12): a small robot with its words on hover; what the person wrote has none. */
export function AgentMark({ size = 12 }: { size?: number }) {
  const { t } = useTranslation('shell')
  const label = t('pages.projects.detail.board.addedByAgentMark')
  return (
    <Tooltip label={label} side="bottom">
      <span role="img" aria-label={label} className="inline-flex shrink-0 text-[var(--text-muted)]">
        <Robot size={size} />
      </span>
    </Tooltip>
  )
}
