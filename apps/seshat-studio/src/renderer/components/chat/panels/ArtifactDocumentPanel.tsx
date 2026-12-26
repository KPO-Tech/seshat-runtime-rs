import { useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { gitFolder } from '@renderer/lib/gitFolder'
import { absoluteDocumentPath, type DocumentViewer } from '@renderer/lib/htmlArtifact'
import { useSessionStore } from '@renderer/stores/session'
import { native } from '@renderer/native'
import { PreviewBody, useFaithfulPreview } from './DocumentPreview'
import { OpenInAppButton } from '@renderer/components/files/OpenInAppButton'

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

  // The button sits in the toolbar of the pages. A drawing without one carries it over its corner, or beside the line that says
  // the drawing is only approximate.
  const open = absoluteDocumentPath(path, folder) ? <OpenInAppButton path={path} label={t('chat.panels.documentPreview.open')} onClick={openInOwnApp} /> : null
  const toolbar = preview.state === 'pdf' || (preview.state === 'own' && viewer === 'pdf')
  const approximate = preview.state === 'own' && preview.approximate

  return (
    <div className="relative flex h-full min-h-0 flex-col">
      {approximate && (
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-app-border-subtle px-3 py-1.5">
          <span className="min-w-0 truncate text-[12px] text-app-text-muted">
            {t(approximate === 'failed' ? 'chat.panels.documentPreview.approximateFailed' : 'chat.panels.documentPreview.approximate')}
          </span>
          {open}
        </div>
      )}
      {!toolbar && !approximate && open && <div className="absolute right-2 top-2 z-10">{open}</div>}
      <div className="min-h-0 flex-1 overflow-hidden">
        <PreviewBody preview={preview} source={url} viewer={viewer} load={load} filename={filename} actions={toolbar ? open : undefined} />
      </div>
    </div>
  )
}
