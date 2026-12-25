import { api } from '@renderer/api/client'
import { DocumentPreview } from './DocumentPreview'
import type { DocumentViewer } from '@renderer/lib/htmlArtifact'

type Props = { fileId: string; viewer: DocumentViewer; filename: string; initialPage?: number; highlight?: { text: string; pages: number[] } }

/** A document of the backend (an attachment, a knowledge source), drawn like the other documents. */
export function LibraryDocument({ fileId, ...props }: Props) {
  return <DocumentPreview key={fileId} source={fileId} load={() => api.getFileDataURL(`/files/${fileId}/content`)} {...props} />
}
