import { useEffect, useState } from 'react'
import { Plug } from '@icon-park/react'
import { PluginCard } from '@renderer/components/plugins/PluginCard'
import { PageHeader, PRIMARY_BUTTON, SECONDARY_BUTTON } from '../components/PageHeader'
import { ListSearch, Pills } from '../components/Pills'
import { ConnectorIcon } from './ConnectorIcons'
import { ConnectorCard } from './ConnectorCard'
import { connectorCatalog } from './connectorCatalog'
import {
  connectStaticAccount,
  disconnectConnectorAccount,
  fetchConnectorAccounts,
  fetchCorpora,
  fetchDriveAccounts,
  runConnectorAction,
  startConnectorOAuth,
  syncConnectorAccount
} from './connectorsApi'
import { FolderPlanModal } from './FolderPlanModal'
import { StaticConnectorForm } from './StaticConnectorForm'
import { YourFolders } from './YourFolders'
import { AddSourceDialog } from '../collections/AddSourceDialog'
import { type KnowledgeSource } from '../collections/sourcesApi'
import { useCollectionList } from '../collections/useCollectionList'
import { useDeviceMode } from '../useCanManage'
import type { ConnectAccountPayload, ConnectorAccount, ConnectorDefinition, ConnectorKind, Corpus } from './connectorTypes'
import { useTranslation } from 'react-i18next'

export function ConnectorsConfig() {
  const { t } = useTranslation('knowledge/sources')
  const [accountsByKind, setAccountsByKind] = useState<Record<string, ConnectorAccount[]>>({})
  const [corpora, setCorpora] = useState<Corpus[]>([])
  const [connecting, setConnecting] = useState<ConnectorDefinition | null>(null)
  const [loading, setLoading] = useState(true)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<'all' | 'Knowledge' | 'Actions'>('all')
  const [openKind, setOpenKind] = useState<string | null>(null)
  const [folderOpen, setFolderOpen] = useState(false)
  const mode = useDeviceMode()
  const folders = useCollectionList()
  const [analysing, setAnalysing] = useState<KnowledgeSource | null>(null)
  const [message, setMessage] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null)

  async function load() {
    setLoading(true)
    setMessage(null)
    try {
      const [nextCorpora, driveAccounts, ...genericAccounts] = await Promise.all([
        fetchCorpora(),
        fetchDriveAccounts(),
        ...connectorCatalog.filter((item) => item.kind !== 'gdrive').map((item) => fetchConnectorAccounts(item.kind, item.accountPathKind))
      ])
      setCorpora(nextCorpora)
      const nextAccounts: Record<string, ConnectorAccount[]> = { gdrive: driveAccounts }
      connectorCatalog.filter((item) => item.kind !== 'gdrive').forEach((item, index) => {
        nextAccounts[item.kind] = genericAccounts[index] ?? []
      })
      setAccountsByKind(nextAccounts)
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to load connectors.' })
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void load()
  }, [])

  async function handleConnect(definition: ConnectorDefinition) {
    if (definition.mode === 'oauth') {
      setBusyId(definition.kind)
      setMessage(null)
      try {
        const started = await startConnectorOAuth(definition.oauthStartPath ?? `/connectors/${definition.kind}/oauth/start`)
        if (started.authorization_url) {
          window.open(started.authorization_url, '_blank')
          setMessage({ tone: 'ok', text: t('pages.knowledge.sources.connectorsConfig.oauthFlowOpenedRefreshThis') })
        }
      } catch (err) {
        setMessage({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to start OAuth.' })
      } finally {
        setBusyId(null)
      }
      return
    }
    setConnecting(definition)
  }

  async function handleStaticConnect(definition: ConnectorDefinition, payload: ConnectAccountPayload) {
    setBusyId(definition.kind)
    setMessage(null)
    try {
      await connectStaticAccount(definition.kind, payload)
      setConnecting(null)
      await load()
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to connect account.' })
    } finally {
      setBusyId(null)
    }
  }

  async function handleDisconnect(definition: ConnectorDefinition, account: ConnectorAccount) {
    setBusyId(account.id)
    setMessage(null)
    try {
      await disconnectConnectorAccount(definition.kind, account.id)
      await load()
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : 'Failed to disconnect account.' })
    } finally {
      setBusyId(null)
    }
  }

  async function handleSync(definition: ConnectorDefinition, account: ConnectorAccount, corpusId: string) {
    setBusyId(account.id)
    setMessage(null)
    try {
      const result = await syncConnectorAccount(definition.kind, account.id, corpusId)
      setMessage({ tone: 'ok', text: t('pages.knowledge.sources.connectorsConfig.syncComplete', { count: result.ingested ?? 0 }) })
      await load()
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : 'Sync failed.' })
    } finally {
      setBusyId(null)
    }
  }

  async function handleAction(definition: ConnectorDefinition, account: ConnectorAccount) {
    setBusyId(account.id)
    setMessage(null)
    try {
      const result = await runConnectorAction(definition.kind, account.id, 'ping', {})
      setMessage({ tone: result.Success ?? result.success ? 'ok' : 'error', text: result.Message ?? result.message ?? 'Action completed.' })
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : 'Action failed.' })
    } finally {
      setBusyId(null)
    }
  }

  const needle = query.trim().toLowerCase()
  const matching = connectorCatalog.filter((item) => `${item.title} ${t(item.description)}`.toLowerCase().includes(needle))
  // A folder of this computer is analysed on this computer only: a device paired with an organization keeps its collections on the server.
  const showFolder = mode === 'standalone' && (filter === 'all' || filter === 'Knowledge') && LOCAL_FOLDER_TEXT.includes(needle)
  const groups = (['Knowledge', 'Actions'] as const)
    .filter((group) => filter === 'all' || filter === group)
    .map((group) => ({ group, items: matching.filter((item) => item.category === group) }))
    .filter((entry) => entry.items.length > 0 || (entry.group === 'Knowledge' && showFolder))
  const opened = connectorCatalog.find((item) => item.kind === openKind) ?? null
  // The folders already added, shown above what can be added; only on this computer, and only for what the search keeps.
  const myFolders = mode === 'standalone' && (filter === 'all' || filter === 'Knowledge') ? folders.sources.filter((source) => !needle || `${source.name} ${source.root}`.toLowerCase().includes(needle)) : []

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden px-8 pt-5">
      <PageHeader
        icon={<Plug theme="filled" size={24} fill="currentColor" />}
        title={t('pages.knowledge.sources.connectorsConfig.sources')}
        text={t('pages.knowledge.sources.connectorsConfig.thePlacesYourDocumentsLive')}
        actions={
          <>
            <button type="button" onClick={() => void load()} disabled={loading} className={SECONDARY_BUTTON}>
              {loading ? t('pages.knowledge.sources.connectorsConfig.loading') : t('pages.knowledge.sources.connectorsConfig.refresh')}
            </button>
            {mode === 'standalone' && (
              <button type="button" onClick={() => setFolderOpen(true)} className={PRIMARY_BUTTON}>
                <span aria-hidden="true">+</span>
                {t('pages.knowledge.sources.connectorsConfig.addAFolder')}
              </button>
            )}
          </>
        }
      />

      <div className="mt-5 shrink-0">
        <ListSearch value={query} onChange={setQuery} placeholder={t('pages.knowledge.sources.connectorsConfig.searchSources')} />
      </div>

      <div className="mt-4 shrink-0">
        <Pills
          label={t('pages.knowledge.sources.connectorsConfig.kindOfSource')}
          value={filter}
          onChange={(id) => setFilter(id as typeof filter)}
          items={[
            { id: 'all', label: t('pages.knowledge.sources.connectorsConfig.all'), count: connectorCatalog.length + (mode === 'standalone' ? 1 : 0) },
            { id: 'Knowledge', label: t('pages.knowledge.sources.connectorsConfig.knowledge'), count: connectorCatalog.filter((item) => item.category === 'Knowledge').length + (mode === 'standalone' ? 1 : 0) },
            { id: 'Actions', label: t('pages.knowledge.sources.connectorsConfig.actions'), count: connectorCatalog.filter((item) => item.category === 'Actions').length }
          ]}
        />
      </div>

      {message && (
        <div className={[
          'mt-4 shrink-0 rounded-lg border bg-[var(--surface-panel)] px-4 py-2.5 text-[12.5px] font-semibold',
          message.tone === 'ok' ? 'border-[var(--accent-success)]/35 text-[var(--accent-success)]' : 'border-[var(--accent-danger)]/40 text-[var(--accent-danger)]'
        ].join(' ')}>
          {message.text}
        </div>
      )}

      {loading ? (
        <div className="flex flex-1 items-center justify-center text-[13px] font-semibold text-[var(--text-muted)]">{t('pages.knowledge.sources.connectorsConfig.loading')}</div>
      ) : groups.length === 0 && myFolders.length === 0 ? (
        <div className="flex flex-1 items-center justify-center pb-16 text-[13px] font-semibold text-[var(--text-muted)]">{t('pages.knowledge.sources.connectorsConfig.noSourcesMatchYourSearch')}</div>
      ) : (
        <div className="no-scrollbar mt-5 min-h-0 flex-1 space-y-8 overflow-y-auto pb-8">
          {myFolders.length > 0 && (
            <div>
              <h2 className="m-0 text-[14.5px] font-semibold text-[var(--text-primary)]">
                {t('pages.knowledge.sources.connectorsConfig.yourFolders')} <span className="font-normal text-[var(--text-muted)]">{myFolders.length}</span>
              </h2>
              <YourFolders
                sources={myFolders}
                onAnalyse={setAnalysing}
                onChanged={folders.reload}
                onError={(text) => setMessage({ tone: 'error', text })}
              />
            </div>
          )}
          {groups.map(({ group, items }) => (
            <div key={group}>
              <h2 className="m-0 text-[14.5px] font-semibold text-[var(--text-primary)]">{group}</h2>
              <div className="mt-3 grid grid-cols-[repeat(auto-fill,minmax(290px,1fr))] gap-3">
                {group === t('pages.knowledge.sources.connectorsConfig.knowledge') && showFolder && (
                  <PluginCard
                    title={t('pages.knowledge.sources.connectorsConfig.localFolder')}
                    description={t('pages.knowledge.sources.connectorsConfig.addAFolderOfThis')}
                    icon={<FolderIcon />}
                    connected={false}
                    onOpen={() => setFolderOpen(true)}
                  />
                )}
                {items.map((definition) => {
                  const accounts = accountsByKind[definition.kind] ?? []
                  const needsAttention = accounts.some((account) => Boolean(account.last_error))
                  return (
                    <PluginCard
                      key={definition.kind}
                      title={definition.title}
                      description={t(definition.description)}
                      icon={<ConnectorIcon kind={definition.kind} size={34} />}
                      connected={accounts.length > 0}
                      needsAttention={needsAttention}
                      onOpen={() => setOpenKind(definition.kind)}
                    />
                  )
                })}
              </div>
            </div>
          ))}
        </div>
      )}

      {folderOpen && (
        <AddSourceDialog
          onClose={() => setFolderOpen(false)}
          onAdded={async (source) => {
            setFolderOpen(false)
            await folders.reload()
            setAnalysing(source)
          }}
        />
      )}

      {analysing && <FolderPlanModal source={analysing} onClose={() => setAnalysing(null)} onCreated={() => void folders.reload()} />}

      {opened && (
        <div className="fixed inset-0 z-[80] flex items-center justify-center bg-black/55 px-8 py-8 backdrop-blur-sm" onMouseDown={() => setOpenKind(null)}>
          <div
            className="relative flex max-h-[85vh] w-full max-w-[640px] flex-col overflow-hidden rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] shadow-[0_26px_90px_rgba(0,0,0,0.45)]"
            onMouseDown={(event) => event.stopPropagation()}
          >
            <button type="button" onClick={() => setOpenKind(null)} aria-label={t('pages.knowledge.sources.connectorsConfig.close')} className="absolute right-4 top-4 z-10 flex size-8 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-[var(--surface-muted)] hover:text-[var(--text-primary)]">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" /></svg>
            </button>
            <div className="no-scrollbar min-h-0 flex-1 space-y-3 overflow-y-auto p-4 pt-12">
              {connecting?.kind === opened.kind && (
                <StaticConnectorForm
                  kind={connecting.kind as ConnectorKind}
                  saving={busyId === connecting.kind}
                  onCancel={() => setConnecting(null)}
                  onSubmit={(payload) => handleStaticConnect(connecting, payload)}
                />
              )}
              <ConnectorCard
                definition={opened}
                accounts={accountsByKind[opened.kind] ?? []}
                corpora={corpora}
                busy={Boolean(busyId)}
                onConnect={() => void handleConnect(opened)}
                onDisconnect={(account) => void handleDisconnect(opened, account)}
                onSync={(account, corpusId) => void handleSync(opened, account, corpusId)}
                onRunAction={(account) => void handleAction(opened, account)}
              />
            </div>
          </div>
        </div>
      )}
    </section>
  )
}

const LOCAL_FOLDER_TEXT = 'local folder add a folder of this computer as a source. nothing is read until you analyse it.'

function FolderIcon() {
  return (
    <span className="flex size-[34px] shrink-0 items-center justify-center rounded-[9px] bg-[var(--accent-primary)]/12 text-[var(--accent-text)]">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.2a1.5 1.5 0 0 1 1.1.5l1.2 1.4a1.5 1.5 0 0 0 1.1.5h7.4A1.5 1.5 0 0 1 21 9.9v8.6a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5Z" />
      </svg>
    </span>
  )
}
