// Under a command's row, the files it changed (25.4), marked as the Files panel marks them; a click opens one there.
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { TONE_TEXT } from '@renderer/components/files/decoration'
import { callFiles } from '@renderer/lib/changedFiles'
import { LETTER_OF, TONE_OF } from '@renderer/lib/folderChanges'
import { useUIStore } from '@renderer/stores/ui'

/** The files named before the rest is asked for. */
const SHOWN = 6

export function CommandFiles({ metadata, sessionId }: { metadata: Record<string, unknown> | undefined; sessionId?: string }) {
  const { t } = useTranslation('chat')
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const [all, setAll] = useState(false)
  const files = callFiles(metadata)
  if (files.length === 0) return null
  const shown = all ? files : files.slice(0, SHOWN)
  const more = files.length - shown.length

  return (
    <ul className="m-0 flex list-none flex-wrap items-center gap-x-3 gap-y-0.5 py-0.5 pl-[28px] pr-2">
      {shown.map((file) => (
        <li key={file.path} className="min-w-0">
          <button
            type="button"
            title={file.path}
            onClick={() => openRightPanel({ kind: 'files', title: t('chat.tools.toolLineItem.files'), sessionId, focusPath: file.path })}
            className="flex max-w-[260px] cursor-pointer items-center gap-1 rounded border-0 bg-transparent px-1 py-0 text-[10.5px] leading-[17px] hover:bg-[var(--surface-hover)]"
          >
            <span className={`font-mono font-bold ${TONE_TEXT[TONE_OF[file.kind]]}`}>{LETTER_OF[file.kind]}</span>
            <span className={`truncate ${TONE_TEXT[TONE_OF[file.kind]]} ${file.kind === 'removed' ? 'line-through' : ''}`}>{file.path.slice(file.path.lastIndexOf('/') + 1)}</span>
          </button>
        </li>
      ))}
      {more > 0 && (
        <li>
          <button type="button" onClick={() => setAll(true)} className="cursor-pointer rounded border-0 bg-transparent px-1 py-0 text-[10.5px] leading-[17px] text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text">
            {t('chat.tools.toolLineItem.moreFiles', { count: more })}
          </button>
        </li>
      )}
      {metadata?.changed_files_truncated === true && <li className="text-[10.5px] text-app-text-muted">…</li>}
    </ul>
  )
}
