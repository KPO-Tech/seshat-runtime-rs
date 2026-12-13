import { toolFilePath } from '@renderer/lib/toolFilePath'
import { ErrorPre, Section } from '../common'
import { DiffView, resolveDiffRows } from '../DiffView'
import type { ToolViewProps } from '../types'
import { useTranslation } from 'react-i18next'

export function EditToolView({ tool, result, expanded }: ToolViewProps) {
  const { t } = useTranslation('chat')
  const filePath = toolFilePath(tool.input)
  const diff = resolveDiffRows(tool)

  return (
    <>
      {diff && diff.rows.length > 0 && (
        <DiffView filePath={filePath} rows={diff.rows} addCount={diff.addCount} delCount={diff.delCount} expanded={expanded} />
      )}

      {result?.isError && result.content && (
        <Section label={t('chat.tools.renderers.editToolView.error')}>
          <ErrorPre content={result.content} />
        </Section>
      )}
    </>
  )
}
