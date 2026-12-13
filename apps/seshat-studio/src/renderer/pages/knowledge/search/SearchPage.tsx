import { useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate } from 'react-router'
import { Message, Search as SearchIcon, Sort } from '@icon-park/react'
import { flattenRightPanels, useUIStore } from '@renderer/stores/ui'
import { useCollections } from '../chat/useCollections'
import { openDocument, passageTarget } from '../collections/openDocument'
import { ChoiceSelect } from '../components/ChoiceSelect'
import { PageHeader } from '../components/PageHeader'
import { Pills } from '../components/Pills'
import { queryTerms } from './highlight'
import { looksLikeQuestion } from './question'
import { fetchDocuments } from './libraryApi'
import { ResultRow, type View } from './ResultRow'
import { MAX_PASSAGES } from './searchApi'
import { SearchBar } from './SearchBar'
import { facetsOf, filterDocs, groupDocs, KIND_LABEL, KIND_ORDER, NO_FILTERS, sortDocs, withListing, type Doc, type Facets, type Filters, type Hit, type SortKey } from './searchModel'
import { useLibrary } from './useLibrary'
import { useLibraryTotals } from './useLibraryTotals'
import { useSearch } from './useSearch'
import { useTranslation } from 'react-i18next'

const ALL = '__all__'

export function SearchPage() {
  const { t } = useTranslation('knowledge/search')
  const navigate = useNavigate()
  const { collections, failed: collectionsFailed } = useCollections()
  const { state, run, reset } = useSearch()
  const [query, setQuery] = useState('')
  const [filters, setFilters] = useState<Filters>(NO_FILTERS)
  const [sort, setSort] = useState<SortKey | null>(null)
  const [view, setView] = useState<View>('list')
  const [openError, setOpenError] = useState<string | null>(null)
  // What is known of the documents a search found (when they were added, how many passages they hold).
  const [listing, setListing] = useState<Doc[]>([])
  // The document open in the viewer on the right, to mark its row.
  const openFileId = useUIStore((s) => flattenRightPanels(s.rightColumns).find((panel) => panel.documentFileId)?.documentFileId ?? null)

  const done = state.phase === 'done'
  const searching = state.phase !== 'idle'
  const terms = useMemo(() => queryTerms(state.phase === 'idle' ? '' : state.query), [state])

  // Before a search the documents are read a page at a time, narrowed and sorted by the database: whatever the number of documents,
  // only the pages that are scrolled to are read. After a search the few passages found are narrowed here.
  const browseSort = sort === 'name' ? 'name' : 'recent'
  const totals = useLibraryTotals()
  const library = useLibrary({ corpusIds: [...filters.collectionIds], kind: filters.kind, sort: browseSort, enabled: !searching })

  const found = useMemo<Doc[]>(() => (state.phase === 'done' ? withListing(groupDocs(state.hits), listing) : []), [state, listing])
  const inCollections = useMemo(() => filterDocs(found, { ...filters, kind: null }), [found, filters])
  const ofKind = useMemo(() => filterDocs(found, { ...filters, collectionIds: new Set() }), [found, filters])
  const sortKey: SortKey = sort ?? (done ? 'relevance' : 'recent')
  const shown = useMemo(() => (done ? sortDocs(filterDocs(found, filters), sortKey) : library.docs), [done, found, filters, sortKey, library.docs])

  const facets: Facets = useMemo(() => {
    if (done) return { collections: facetsOf(ofKind).collections, kinds: facetsOf(inCollections).kinds }
    return {
      collections: library.collections,
      kinds: KIND_ORDER.filter((kind) => (library.kinds[kind] ?? 0) > 0).map((kind) => ({ kind, count: library.kinds[kind] ?? 0 }))
    }
  }, [done, ofKind, inCollections, library.collections, library.kinds])
  const collectionsTotal = facets.collections.reduce((sum, item) => sum + item.count, 0)
  // Before a search the kinds are counted over the whole library; after one, over the documents it found, as the collections are.
  const kinds = done ? facets.kinds : totals.kinds.length > 0 ? totals.kinds : facets.kinds
  const kindsTotal = done ? inCollections.length : totals.total
  const resultCount = done ? shown.length : library.total

  // Where a search looks: the one collection chosen on the left before it, else all of them.
  const scopeId = filters.collectionIds.size === 1 ? [...filters.collectionIds][0] : null
  const scopeName = collections.find((item) => item.id === scopeId)?.name ?? null

  // Clearing the bar goes back to the list of documents, and closes the document that was open beside the results: it belonged to the search.
  const closeRightPanel = useUIStore((s) => s.closeRightPanel)
  const lastQuery = useRef(query)
  useEffect(() => {
    if (query === '' && state.phase !== 'idle') reset()
    if (query === '' && lastQuery.current !== '') {
      for (const panel of flattenRightPanels(useUIStore.getState().rightColumns)) if (panel.documentFileId) closeRightPanel(panel.id)
    }
    lastQuery.current = query
  }, [query, state.phase, reset, closeRightPanel])

  // A new search starts from every document again, and the documents it found are asked for what the listing knows of them.
  useEffect(() => {
    setFilters(NO_FILTERS)
    setOpenError(null)
    setSort(null)
    setListing([])
    if (state.phase !== 'done') return
    let cancelled = false
    const fileIds = [...new Set(state.hits.map((hit) => hit.fileId))]
    if (fileIds.length > 0) {
      fetchDocuments({ fileIds, limit: 100 })
        .then((page) => !cancelled && setListing(page.docs))
        .catch(() => undefined)
    }
    return () => {
      cancelled = true
    }
  }, [state.phase === 'done' ? state.query : null])

  // The end of the list is scrolled to: the next page.
  const sentinel = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const node = sentinel.current
    if (!node || done) return
    const observer = new IntersectionObserver((entries) => entries.some((entry) => entry.isIntersecting) && library.loadMore(), { rootMargin: '240px' })
    observer.observe(node)
    return () => observer.disconnect()
  }, [done, library.loadMore, library.docs.length])

  const submit = () => void run(query, scopeId)
  // A search that reads as a question is answered better by Ask, which writes the answer from the passages: it is offered beside the bar.
  const asking = done && shown.length > 0 && looksLikeQuestion(state.query)
  const ask = () => navigate('/knowledge', { state: { question: state.phase === 'done' ? state.query : query } })

  const toggleCollection = (id: string) =>
    setFilters((current) => {
      const next = new Set(current.collectionIds)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return { ...current, collectionIds: next }
    })

  // A result opens its document at the passage found, with the passage marked; a document only listed (no search) opens on its first page.
  async function open(doc: Doc, hit?: Hit) {
    setOpenError(null)
    try {
      const target = hit ? passageTarget(hit.text, hit.pages) : undefined
      if (!(await openDocument({ fileId: doc.fileId, name: doc.path }, doc.corpusId, target?.page, target?.highlight))) setOpenError(t('pages.knowledge.search.searchPage.noPreview', { name: doc.name }))
    } catch {
      setOpenError(t('pages.knowledge.search.searchPage.couldNotOpen', { name: doc.name }))
    }
  }

  const sortOptions: [SortKey, string][] = done
    ? [
        ['relevance', t('pages.knowledge.search.searchPage.mostRelevant')],
        ['recent', t('pages.knowledge.search.searchPage.recentlyAdded')],
        ['name', t('pages.knowledge.search.searchPage.nameSort')]
      ]
    : [
        ['recent', t('pages.knowledge.search.searchPage.recentlyAdded')],
        ['name', t('pages.knowledge.search.searchPage.nameSort')]
      ]

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden px-8 pb-4 pt-5">
      <PageHeader
        icon={<SearchIcon theme="filled" size={24} fill="currentColor" />}
        title={t('pages.knowledge.search.searchPage.search')}
        text={scopeName ? t('pages.knowledge.search.searchPage.subtitleScoped', { name: scopeName }) : t('pages.knowledge.search.searchPage.subtitleAll')}
      />
      <section className="mt-5 shrink-0">
        <div className="flex items-center gap-3">
          <div className="min-w-0 flex-1">
            <SearchBar
              value={query}
              busy={state.phase === 'loading'}
              autoFocus
              placeholder={scopeName ? t('pages.knowledge.search.searchPage.placeholderScoped', { name: scopeName }) : undefined}
              onChange={setQuery}
              onSubmit={submit}
            />
          </div>
          {asking && (
            <button
              type="button"
              onClick={ask}
              title={t('pages.knowledge.search.searchPage.answerThisQuestionFromYour')}
              className="flex h-11 shrink-0 cursor-pointer items-center gap-2 rounded-xl border border-[color-mix(in_srgb,var(--accent-primary)_55%,var(--border-soft))] bg-[color-mix(in_srgb,var(--accent-primary)_12%,transparent)] px-3.5 text-[13px] font-semibold text-[var(--accent-text)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-primary)_20%,transparent)]"
            >
              <Message size={15} />
              {t('pages.knowledge.search.searchPage.askSeshat')}
            </button>
          )}
        </div>

        {collectionsFailed && (
          <p className="mb-0 mt-2 text-[12.5px] text-[var(--accent-danger)]" role="alert">
            {t('pages.knowledge.search.searchPage.theCollectionsCouldNotBe')}
          </p>
        )}
      </section>

      {openFileId === null && (done ? found.length > 0 : library.total > 0 || facets.collections.length > 0) && (
        <div className="mt-4 shrink-0">
          <Pills
            label={t('pages.knowledge.search.searchPage.collections')}
            value={filters.collectionIds.size === 0 ? new Set([ALL]) : filters.collectionIds}
            onChange={(id) => (id === ALL ? setFilters({ ...filters, collectionIds: new Set() }) : toggleCollection(id))}
            items={[
              { id: ALL, label: t('pages.knowledge.search.searchPage.allCollections'), count: collectionsTotal },
              ...facets.collections.map((collection) => ({ id: collection.id, label: collection.name, count: collection.count }))
            ]}
          />
        </div>
      )}

      <div className="mt-4 flex min-h-0 flex-1 gap-3">
        <section className="@container flex min-h-0 min-w-0 flex-1 flex-col">
          <div className="mb-2.5 flex shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-2">
            <h2 className="m-0 flex items-center gap-2 text-[14.5px] font-semibold text-[var(--text-primary)]">
              {done ? t('pages.knowledge.search.searchPage.results') : t('pages.knowledge.search.searchPage.documents')}
              {(done || library.total > 0) && <span className="text-[12.5px] font-normal text-[var(--text-muted)]">{resultCount}</span>}
            </h2>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
              {done && shown.length > 0 && !asking && (
                <button
                  type="button"
                  onClick={ask}
                  title={t('pages.knowledge.search.searchPage.askAQuestionAboutThis')}
                  className="flex shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap border-0 bg-transparent p-0 text-[12px] text-[var(--accent-text)] hover:underline"
                >
                  <Message size={12} />
                  <span>
                    {t('pages.knowledge.search.searchPage.ask')}<span className="hidden @2xl:inline"> {t('pages.knowledge.search.searchPage.aQuestionAboutThis')}</span>
                  </span>
                </button>
              )}
              {kinds.length > 0 && (
                <ChoiceSelect
                  label={t('pages.knowledge.search.searchPage.type')}
                  choices={[['', t('pages.knowledge.search.searchPage.allTypes', { count: kindsTotal })], ...kinds.map(({ kind, count }) => [kind, `${t(KIND_LABEL[kind])} (${count})`] as const)]}
                  value={filters.kind ?? ''}
                  onChange={(value) => setFilters({ ...filters, kind: value === '' ? null : (value as NonNullable<Filters['kind']>) })}
                />
              )}
              <ChoiceSelect label={t('pages.knowledge.search.searchPage.sort')} icon={<Sort size={12} />} choices={sortOptions} value={sortKey} onChange={setSort} />
              <div className="flex overflow-hidden rounded-[9px] border border-app-border-subtle" role="group" aria-label={t('pages.knowledge.search.searchPage.view')}>
                {(['list', 'grid'] as const).map((mode) => (
                  <button
                    key={mode}
                    type="button"
                    aria-pressed={view === mode}
                    onClick={() => setView(mode)}
                    className={['h-8 w-11 cursor-pointer border-0 text-[12px] font-medium', view === mode ? 'bg-[var(--surface-hover)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'].join(' ')}
                  >
                    {mode === 'list' ? t('pages.knowledge.search.searchPage.list') : t('pages.knowledge.search.searchPage.grid')}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div className="no-scrollbar min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
            {state.phase === 'loading' && <p className="m-0 text-[13px] text-[var(--text-muted)]">{t('pages.knowledge.search.searchPage.searching')}</p>}

            {state.phase === 'failed' && (
              <p className="m-0 text-[13px] text-[var(--accent-danger)]" role="alert">
                {t('pages.knowledge.search.searchPage.theSearchCouldNotBe')}
              </p>
            )}

            {openError && (
              <p className="mb-2 mt-0 text-[12.5px] text-[var(--accent-danger)]" role="alert">
                {openError}
              </p>
            )}

            {state.phase !== 'loading' && state.phase !== 'failed' && (
              <>
                {!done && library.loading && library.docs.length === 0 && <p className="m-0 text-[13px] text-[var(--text-muted)]">{t('pages.knowledge.search.searchPage.readingYourDocuments')}</p>}
                {!done && !library.loading && library.failed && library.docs.length === 0 && (
                  <p className="m-0 text-[13px] text-[var(--accent-danger)]" role="alert">
                    {t('pages.knowledge.search.searchPage.theDocumentsCouldNotBe')}
                  </p>
                )}
                {!done && !library.loading && !library.failed && library.total === 0 && (
                  <p className="m-0 text-[13px] leading-[20px] text-[var(--text-secondary)]">
                    {filters.collectionIds.size > 0 || filters.kind ? t('pages.knowledge.search.searchPage.noDocumentIsLeftWith') : t('pages.knowledge.search.searchPage.noDocumentIsIndexedYet')}
                  </p>
                )}
                {done && found.length === 0 && (
                  <p className="m-0 rounded-xl border border-app-border-subtle px-4 py-3.5 text-[13px] leading-[20px] text-[var(--text-secondary)]">
                    {scopeName ? t('pages.knowledge.search.searchPage.nothingIn', { name: scopeName }) : t('pages.knowledge.search.searchPage.nothingAnswersThis')} {t('pages.knowledge.search.searchPage.tryWording')}
                  </p>
                )}
                {done && found.length > 0 && shown.length === 0 && <p className="m-0 text-[13px] text-[var(--text-secondary)]">{t('pages.knowledge.search.searchPage.noDocumentIsLeftWith')}</p>}
                {shown.length > 0 && (
                  <ul className={['m-0 list-none gap-2.5 p-0', view === 'grid' ? 'grid grid-cols-1 @2xl:grid-cols-2 @6xl:grid-cols-3' : 'flex flex-col'].join(' ')}>
                    {shown.map((doc, index) => (
                      <ResultRow
                        key={doc.key}
                        doc={doc}
                        terms={terms}
                        view={view}
                        opened={doc.fileId === openFileId}
                        topScore={done ? shown.reduce((top, item) => Math.max(top, item.score), 0) : undefined}
                        best={done && sortKey === 'relevance' && index === 0 && shown.length > 1}
                        onOpen={(hit) => void open(doc, hit)}
                      />
                    ))}
                  </ul>
                )}
                {!done && <div ref={sentinel} className="h-px" aria-hidden="true" />}
                {!done && library.hasMore && <p className="m-0 py-3 text-center text-[12px] text-[var(--text-muted)]">{t('pages.knowledge.search.searchPage.loadingMoreDocuments')}</p>}
                {done && state.hits.length >= MAX_PASSAGES && <p className="m-0 mt-3 text-center text-[12px] text-[var(--text-muted)]">{t('pages.knowledge.search.searchPage.bestShown', { count: MAX_PASSAGES })}</p>}
              </>
            )}
          </div>
        </section>

      </div>
    </div>
  )
}
