import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'
import { DocxPreviewPanel } from './DocxPreviewPanel'
import { PDFViewerPanel } from './PDFViewerPanel'
import { PptxPreviewPanel } from './PptxPreviewPanel'
import { XlsxPreviewPanel } from './XlsxPreviewPanel'
import type { DocumentViewer } from '@renderer/lib/htmlArtifact'

export type FaithfulPreview =
  | { state: 'loading' }
  | { state: 'pdf'; dataUrl: string }
  // The page's own drawing of the format: all there is when the machine has no LibreOffice (or for a workbook).
  | { state: 'own'; approximate: false | 'no-libreoffice' | 'failed' }

/**
 * Word and PowerPoint files go through LibreOffice to a PDF (the shell does it, see electron/pdfPreview.mjs); without LibreOffice
 * the page's own, approximate drawing is the fallback. `source` names the bytes `load` reads: they are read again when it changes,
 * not with each new `load` function.
 */
export function useFaithfulPreview(source: string, viewer: DocumentViewer, load: () => Promise<string>): FaithfulPreview {
  const [answer, setAnswer] = useState<{ source: string; preview: FaithfulPreview }>({ source, preview: { state: 'loading' } })
  const loadRef = useRef(load)
  loadRef.current = load

  useEffect(() => {
    let cancelled = false
    const set = (preview: FaithfulPreview) => {
      if (!cancelled) setAnswer({ source, preview })
    }
    set({ state: 'loading' })
    const convert = native?.convertToPdf
    if (viewer === 'pdf' || viewer === 'xlsx' || !convert) {
      set({ state: 'own', approximate: false })
    } else {
      loadRef
        .current()
        .then((dataUrl) => convert(dataUrl, viewer))
        .then((made) => set(made.ok ? { state: 'pdf', dataUrl: made.dataUrl } : { state: 'own', approximate: made.reason === 'no-libreoffice' ? 'no-libreoffice' : 'failed' }))
        .catch(() => set({ state: 'own', approximate: 'failed' }))
    }
    return () => {
      cancelled = true
    }
  }, [source, viewer])

  return answer.source === source ? answer.preview : { state: 'loading' }
}

type BodyProps = {
  preview: FaithfulPreview
  source: string
  viewer: DocumentViewer
  load: () => Promise<string>
  filename: string
  // The page or slide to open at, and the passage to mark there.
  initialPage?: number
  highlight?: { text: string; pages: number[] }
  /** Buttons for the toolbar of the pages; a drawing without a toolbar is given them by its caller. */
  actions?: ReactNode
}

export function PreviewBody({ preview, source, viewer, load, filename, initialPage, highlight, actions }: BodyProps) {
  const { t } = useTranslation('chat')
  if (preview.state === 'loading') {
    return <div className="flex h-full items-center justify-center p-8 text-[13px] text-app-text-muted">{t('chat.panels.documentPreview.preparing')}</div>
  }
  if (preview.state === 'pdf') {
    return <PDFViewerPanel key={source} load={() => Promise.resolve(preview.dataUrl)} filename={filename} initialPage={initialPage} highlight={highlight} actions={actions} />
  }
  if (viewer === 'pdf') return <PDFViewerPanel key={source} load={load} filename={filename} initialPage={initialPage} highlight={highlight} actions={actions} />
  if (viewer === 'docx') return <DocxPreviewPanel key={source} load={load} filename={filename} highlight={highlight} />
  if (viewer === 'pptx') return <PptxPreviewPanel key={source} load={load} filename={filename} initialSlide={initialPage} highlight={highlight} />
  return <XlsxPreviewPanel key={source} load={load} filename={filename} highlight={highlight} />
}

type Props = Omit<BodyProps, 'preview'>

/** A document drawn as faithfully as this machine can, with a line that says so when the drawing is only approximate. */
export function DocumentPreview(props: Props) {
  const { t } = useTranslation('chat')
  const preview = useFaithfulPreview(props.source, props.viewer, props.load)
  const approximate = preview.state === 'own' && preview.approximate
  return (
    <div className="flex h-full min-h-0 flex-col">
      {approximate && (
        <div className="shrink-0 truncate border-b border-app-border-subtle px-3 py-1.5 text-[12px] text-app-text-muted">
          {t(approximate === 'failed' ? 'chat.panels.documentPreview.approximateFailed' : 'chat.panels.documentPreview.approximate')}
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-hidden">
        <PreviewBody {...props} preview={preview} />
      </div>
    </div>
  )
}
