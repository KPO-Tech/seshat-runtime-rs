import { useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { gitFolder } from '@renderer/lib/gitFolder'
import { absoluteDocumentPath, type DocumentViewer } from '@renderer/lib/htmlArtifact'
import { useSessionStore } from '@renderer/stores/session'
import { native } from '@renderer/native'
import { PreviewBody, useFaithfulPreview } from './DocumentPreview'

type Props = { sessionId: string; path: string; filename: string; viewer: DocumentViewer }

/**
 * A document the agent made, shown faithfully: Word and PowerPoint files go through LibreOffice to a PDF (the shell does it, see
 * electron/pdfPreview.mjs) that the PDF viewer draws at any width; without LibreOffice the page's own, approximate drawing is the fallback.
 * "Open" hands the file to the app that owns the format, the exact view.
 */
export function ArtifactDocumentPanel({ sessionId, path, filename, viewer }: Props) {
  const { t } = useTranslation('chat')
  const folder = useSessionStore((s) => gitFolder(s.sessions.find((item) => item.id === sessionId)))
  const url = `/sessions/${sessionId}/artifact?path=${encodeURIComponent(path)}`
  const load = useCallback(() => api.getFileDataURL(url), [url])
  const preview = useFaithfulPreview(url, viewer, load)

  const openInOwnApp = () => {
    const target = absoluteDocumentPath(path, folder)
    if (target) void native?.openLocalPath(target).catch(() => undefined)
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center justify-between gap-2 border-b border-app-border-subtle px-3 py-1.5">
        <span className="min-w-0 truncate text-[12px] text-app-text-muted">
          {preview.state === 'own' && preview.approximate ? t(preview.approximate === 'failed' ? 'chat.panels.documentPreview.approximateFailed' : 'chat.panels.documentPreview.approximate') : filename}
        </span>
        {absoluteDocumentPath(path, folder) && (
          <button
            type="button"
            onClick={openInOwnApp}
            className="shrink-0 cursor-pointer rounded-md border border-app-border-subtle bg-transparent px-2 py-1 text-[12px] text-app-text hover:bg-[var(--surface-hover)]"
          >
            {t('chat.panels.documentPreview.open')}
          </button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-hidden">
        <PreviewBody preview={preview} source={url} viewer={viewer} load={load} filename={filename} />
      </div>
    </div>
  )
}
