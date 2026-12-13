import { useEffect, useRef, useState, type DragEvent } from 'react'
import { useNavigate, useParams } from 'react-router'
import { Delete, Edit, Left, Upload } from '@icon-park/react'
import { ToastStack, useToast } from '@renderer/components/ui/Toast'
import { getReembedStatus, startReembed } from '@renderer/components/config/knowledge/knowledgeApi'
import { CollectionDialog } from './CollectionDialog'
import { ConfirmDialog } from './ConfirmDialog'
import { addDocument, deleteCollection, indexCollection, removeDocument, retryIndexing, updateCollection, type CollectionFile } from './collectionsApi'
import { DocumentRow } from './DocumentRow'
import { DocumentToolbar } from './DocumentToolbar'
import { arrange, DEFAULT_VIEW, failedFiles, type DocumentView } from './documentOrder'
import { openDocument } from './openDocument'
import { fileState } from './fileStatus'
import { IndexingNotice } from './IndexingNotice'
import { KeywordsOnlyNotice } from './KeywordsOnlyNotice'
import { QuotaPausedNotice } from './QuotaPausedNotice'
import { DEFAULT_SOURCE_ID, sourcePath } from './sourcesApi'
import { useCollectionDetail } from './useCollectionDetail'
import { useTranslation } from 'react-i18next'

const message = (error: unknown, fallback: string) => (error instanceof Error && error.message ? error.message : fallback)

export function CollectionPage() {
  const { t } = useTranslation('knowledge/collections')
  const { id = '' } = useParams()
  const navigate = useNavigate()
  const { collection, files, jobOf, pause, indexingConfigured, loading, failed, reload } = useCollectionDetail(id)
  const { toasts, show } = useToast()
  const [renaming, setRenaming] = useState(false)
  const [indexing, setIndexing] = useState(false)
  const [uploading, setUploading] = useState<string[]>([])
  const [dragging, setDragging] = useState(false)
  const [view, setView] = useState<DocumentView>(DEFAULT_VIEW)
  const [retryingAll, setRetryingAll] = useState(false)
  const [confirming, setConfirming] = useState<{ title: string; message: string; label: string; run: () => Promise<void> } | null>(null)
  const picker = useRef<HTMLInputElement>(null)
  const dragDepth = useRef(0)
  const [reembedding, setReembedding] = useState(false)
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  // Back to the source the collection is in.
  const back = () => navigate(sourcePath(collection?.sourceId || DEFAULT_SOURCE_ID))

  async function add(list: File[]) {
    for (const file of list) {
      setUploading((names) => [...names, file.name])
      try {
        await addDocument(id, file)
      } catch (error) {
        show(`${file.name}: ${message(error, 'could not be added')}`, 'err')
      } finally {
        setUploading((names) => names.filter((name, index) => index !== names.indexOf(file.name)))
        await reload()
      }
    }
  }

  function onDrop(event: DragEvent) {
    event.preventDefault()
    dragDepth.current = 0
    setDragging(false)
    void add(Array.from(event.dataTransfer.files))
  }

  function askRemove(fileId: string, name: string) {
    setConfirming({ title: t('pages.knowledge.collections.collectionPage.removeTheDocument'), message: t('pages.knowledge.collections.collectionPage.removeMessage', { name }), label: t('pages.knowledge.collections.collectionPage.remove'), run: () => remove(fileId) })
  }

  async function indexWaiting() {
    setIndexing(true)
    try {
      const queued = await indexCollection(id)
      show(queued === 0 ? t('pages.knowledge.collections.collectionPage.nothingWaiting') : t('pages.knowledge.collections.collectionPage.queuedForIndexing', { count: queued }), 'ok')
      await reload()
    } catch (error) {
      show(message(error, 'The indexing could not be started'), 'err')
    } finally {
      setIndexing(false)
    }
  }

  async function read(file: CollectionFile) {
    try {
      if (!(await openDocument(file, id))) show(t('pages.knowledge.collections.collectionPage.noPreview', { name: file.name }), 'err')
    } catch (error) {
      show(message(error, 'The document could not be opened'), 'err')
    }
  }

  async function remove(fileId: string) {
    try {
      await removeDocument(id, fileId)
      await reload()
    } catch (error) {
      show(message(error, 'The document could not be removed'), 'err')
    }
  }

  async function retry(fileId: string) {
    try {
      await retryIndexing(id, fileId, jobOf(fileId))
      await reload()
    } catch (error) {
      show(message(error, 'Indexing could not be started'), 'err')
    }
  }

  // The vectors of the documents kept for keywords only are made with the model now in use: the re-embedding of Knowledge, watched here.
  async function indexAgain() {
    setReembedding(true)
    try {
      let status = await startReembed()
      while (mounted.current && status.state === 'running') {
        await new Promise((resolve) => window.setTimeout(resolve, 2000))
        status = await getReembedStatus()
        await reload()
      }
      if (!mounted.current) return
      await reload()
      if (status.state === 'done') show(t('pages.knowledge.collections.collectionPage.indexedWithMeaning'), 'ok')
      else show(status.error || 'The documents could not be indexed again', 'err')
    } catch (error) {
      if (mounted.current) show(message(error, 'The documents could not be indexed again'), 'err')
    } finally {
      if (mounted.current) setReembedding(false)
    }
  }

  // Every failed document is started again, one after the other: the queue runs them in order anyway.
  async function retryFailed() {
    setRetryingAll(true)
    let started = 0
    let refused = 0
    try {
      for (const file of failedFiles(files, (item) => fileState(item, jobOf(item.fileId)))) {
        try {
          await retryIndexing(id, file.fileId, jobOf(file.fileId))
          started += 1
        } catch {
          refused += 1
        }
      }
      show(refused === 0 ? t('pages.knowledge.collections.collectionPage.startedAgain', { count: started }) : t('pages.knowledge.collections.collectionPage.startedRefused', { started, refused }), refused === 0 ? 'ok' : 'err')
      await reload()
    } finally {
      setRetryingAll(false)
    }
  }

  function askRemoveCollection() {
    if (!collection) return
    setConfirming({
      title: t('pages.knowledge.collections.collectionPage.deleteTheCollection'),
      message: t('pages.knowledge.collections.collectionPage.deleteMessage', { name: collection.name, documents: t('pages.knowledge.collections.counts.document', { count: files.length }) }),
      label: t('pages.knowledge.collections.collectionPage.delete'),
      run: removeCollection
    })
  }

  async function removeCollection() {
    try {
      await deleteCollection(id)
      back()
    } catch (error) {
      show(message(error, 'The collection could not be deleted'), 'err')
    }
  }

  async function rename(name: string, description: string) {
    await updateCollection(id, name, description)
    setRenaming(false)
    await reload()
  }

  if (failed && !collection) {
    return (
      <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 px-8 text-center">
        <p className="m-0 text-[13px] text-[var(--accent-danger)]" role="alert">
          {t('pages.knowledge.collections.collectionPage.thisCollectionCouldNotBe')}
        </p>
        <button type="button" onClick={back} className="cursor-pointer border-0 bg-transparent p-0 text-[13px] font-semibold text-[var(--accent-text)] underline">
          {t('pages.knowledge.collections.collectionPage.back')}
        </button>
      </div>
    )
  }

  const passages = files.reduce((total, file) => total + file.chunkCount, 0)
  const indexed = files.filter((file) => file.status === 'ingested').length
  const failedCount = files.filter((file) => fileState(file, jobOf(file.fileId)).tone === 'failed').length
  // Documents of a folder source are indexed on request: the ones with no indexing job yet.
  const waiting = collection?.sourceId ? files.filter((file) => file.status === 'pending' && fileState(file, jobOf(file.fileId)).tone === 'waiting').length : 0
  const shownFiles = arrange(files, (file) => fileState(file, jobOf(file.fileId)), view)
  const keywordsOnly = files.filter((file) => file.keywordsOnly)

  return (
    <div
      className="no-scrollbar relative min-h-0 flex-1 overflow-y-auto px-8 pb-12 pt-8"
      onDragEnter={(event) => {
        if (!event.dataTransfer.types.includes('Files')) return
        dragDepth.current += 1
        setDragging(true)
      }}
      onDragLeave={() => {
        dragDepth.current = Math.max(0, dragDepth.current - 1)
        if (dragDepth.current === 0) setDragging(false)
      }}
      onDragOver={(event) => event.preventDefault()}
      onDrop={onDrop}
    >
      <div className="mx-auto w-full max-w-[880px]" style={{ animation: 'slide-up 360ms cubic-bezier(0.22, 1, 0.36, 1) both' }}>
        <button type="button" onClick={back} className="flex cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-[12.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)]">
          <Left size={13} />
          {t('pages.knowledge.collections.collectionPage.collections')}
        </button>

        {collection && (
          <>
            <div className="mt-4 flex items-start justify-between gap-4">
              <div className="min-w-0">
                <h1 className="m-0 truncate text-[28px] font-normal leading-[1.2] tracking-[-0.01em] text-[var(--text-primary)]" style={{ fontFamily: 'var(--font-app-serif)' }}>
                  {collection.name}
                </h1>
                {collection.description && <p className="mb-0 mt-2 max-w-[600px] text-[13.5px] leading-[21px] text-[var(--text-muted)]">{collection.description}</p>}
                <p className="mb-0 mt-2.5 text-[12px] text-[var(--text-muted)]">
                  {t('pages.knowledge.collections.counts.document', { count: files.length })}
                  {passages > 0 && `   ${t('pages.knowledge.collections.counts.passage', { count: passages })}`}
                  {indexed > 0 && indexed < files.length && `   ${t('pages.knowledge.collections.collectionPage.indexedCount', { count: indexed })}`}
                  {failedCount > 0 && `   ${t('pages.knowledge.collections.collectionPage.failedCount', { count: failedCount })}`}
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => setRenaming(true)}
                  title={t('pages.knowledge.collections.collectionPage.rename')}
                  aria-label={t('pages.knowledge.collections.collectionPage.renameTheCollection')}
                  className="flex size-8 cursor-pointer items-center justify-center rounded-lg border border-app-border-subtle bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
                >
                  <Edit size={14} />
                </button>
                <button
                  type="button"
                  onClick={askRemoveCollection}
                  title={t('pages.knowledge.collections.collectionPage.deleteTheCollection')}
                  aria-label={t('pages.knowledge.collections.collectionPage.deleteTheCollection')}
                  className="flex size-8 cursor-pointer items-center justify-center rounded-lg border border-app-border-subtle bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--accent-danger)]"
                >
                  <Delete size={14} />
                </button>
                {waiting > 0 && (
                  <button
                    type="button"
                    onClick={() => void indexWaiting()}
                    disabled={indexing}
                    className="ml-1 flex cursor-pointer items-center gap-1.5 rounded-[10px] border-0 bg-[var(--accent-primary)] px-3.5 py-2 text-[13px] font-medium text-app-on-primary transition-colors hover:bg-[var(--accent-hover)] disabled:cursor-not-allowed disabled:opacity-60"
                  >
                    {indexing ? t('pages.knowledge.collections.collectionPage.starting') : t('pages.knowledge.collections.collectionPage.indexDocuments', { count: waiting })}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => picker.current?.click()}
                  className={`ml-1 flex cursor-pointer items-center gap-1.5 rounded-[10px] px-3.5 py-2 text-[13px] font-medium transition-colors ${waiting > 0 ? 'border border-app-border-subtle bg-transparent text-[var(--text-primary)] hover:bg-[var(--surface-hover)]' : 'border-0 bg-[var(--accent-primary)] text-app-on-primary hover:bg-[var(--accent-hover)]'}`}
                >
                  <Upload size={14} />
                  {t('pages.knowledge.collections.collectionPage.addDocuments')}
                </button>
                <input
                  ref={picker}
                  type="file"
                  multiple
                  hidden
                  onChange={(event) => {
                    const list = Array.from(event.target.files ?? [])
                    event.target.value = ''
                    void add(list)
                  }}
                />
              </div>
            </div>

            {indexingConfigured === false && (
              <div className="mt-5">
                <IndexingNotice />
              </div>
            )}

            {keywordsOnly.length > 0 && (
              <div className="mt-5">
                <KeywordsOnlyNotice count={keywordsOnly.length} reason={keywordsOnly[0].keywordsReason} busy={reembedding} onIndexAgain={() => void indexAgain()} />
              </div>
            )}

            {pause && (
              <div className="mt-5">
                <QuotaPausedNotice message={pause.message} until={pause.until} />
              </div>
            )}

            {files.length > 1 && (
              <DocumentToolbar view={view} onChange={setView} shown={shownFiles.length} total={files.length} failed={failedCount} retrying={retryingAll} onRetryFailed={() => void retryFailed()} />
            )}

            <ul className={`m-0 ${files.length > 1 ? 'mt-3' : 'mt-6'} list-none p-0`}>
              {uploading.map((name, index) => (
                <li key={`${name}-${index}`} className="flex items-center gap-3 border-0 border-b border-solid border-[var(--border-soft)] px-1 py-2.5 text-[13.5px] text-[var(--text-muted)]">
                  <span className="size-[30px] shrink-0" />
                  <span className="min-w-0 flex-1 truncate">{name}</span>
                  <span className="text-[12px] text-[var(--accent-text)]">{t('pages.knowledge.collections.collectionPage.uploading')}</span>
                </li>
              ))}
              {shownFiles.map((file) => (
                <DocumentRow
                  key={file.fileId}
                  file={file}
                  state={fileState(file, jobOf(file.fileId))}
                  onOpen={() => void read(file)}
                  onRetry={() => void retry(file.fileId)}
                  onRemove={() => askRemove(file.fileId, file.name)}
                />
              ))}
            </ul>

            {files.length > 0 && shownFiles.length === 0 && (
              <p className="mt-6 text-center text-[13px] text-[var(--text-muted)]">
                {t('pages.knowledge.collections.collectionPage.noMatch')}{' '}
                <button type="button" onClick={() => setView(DEFAULT_VIEW)} className="cursor-pointer border-0 bg-transparent p-0 text-[13px] font-semibold text-[var(--accent-text)] underline">
                  {t('pages.knowledge.collections.collectionPage.showAll')}
                </button>
              </p>
            )}

            {!loading && files.length === 0 && uploading.length === 0 && (
              <button
                type="button"
                onClick={() => picker.current?.click()}
                className="mt-6 flex w-full cursor-pointer flex-col items-center gap-2 rounded-2xl border border-dashed border-[var(--border-strong)] bg-transparent px-6 py-14 text-center transition-colors hover:bg-[var(--surface-hover)]"
              >
                <Upload size={20} className="text-[var(--text-muted)]" />
                <span className="text-[14px] text-[var(--text-primary)]">{t('pages.knowledge.collections.collectionPage.dropDocumentsHereOrChoose')}</span>
                <span className="text-[12.5px] text-[var(--text-muted)]">{t('pages.knowledge.collections.collectionPage.pdfWordPowerpointExcelText')}</span>
              </button>
            )}
          </>
        )}
      </div>

      {dragging && (
        <div className="pointer-events-none fixed inset-0 z-[1400] flex items-center justify-center bg-[color-mix(in_srgb,var(--accent-primary)_8%,transparent)]">
          <div className="rounded-2xl border-2 border-dashed border-[var(--accent-primary)] bg-[var(--surface-panel)] px-10 py-8 text-[14px] text-[var(--text-primary)]">{t('pages.knowledge.collections.collectionPage.dropToAdd', { name: collection?.name ?? t('pages.knowledge.collections.collectionPage.theCollection') })}</div>
        </div>
      )}

      {renaming && collection && (
        <CollectionDialog
          title={t('pages.knowledge.collections.collectionPage.renameTheCollection')}
          submitLabel="Save"
          initialName={collection.name}
          initialDescription={collection.description}
          onSubmit={rename}
          onClose={() => setRenaming(false)}
        />
      )}
      {confirming && (
        <ConfirmDialog
          title={confirming.title}
          message={confirming.message}
          confirmLabel={confirming.label}
          onClose={() => setConfirming(null)}
          onConfirm={() => {
            const { run } = confirming
            setConfirming(null)
            void run()
          }}
        />
      )}
      <ToastStack toasts={toasts} />
    </div>
  )
}
