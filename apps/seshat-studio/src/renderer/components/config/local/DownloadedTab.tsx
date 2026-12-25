import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Computer, Download } from '@icon-park/react'
import { ProviderIcon } from '@renderer/components/ui/ProviderIcon'
import { DownloadsCard } from './DownloadsCard'
import { HubBrowser } from './HubBrowser'
import { LocalSettingsCard } from './LocalSettingsCard'
import { ModelList } from './ModelList'
import { OllamaPull } from './OllamaPull'
import { fetchLocalModels, fetchServer } from './localApi'
import type { LlamaServer, LocalModelEntry } from './localTypes'

function Section({ icon, title, hint, children }: { icon: ReactNode; title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="grid grid-cols-[minmax(0,1fr)] gap-3">
      <div className="flex items-center gap-3">
        <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-[var(--surface-hover)] text-[var(--accent-text)]">{icon}</span>
        <div className="min-w-0">
          <h2 className="m-0 text-[15px] font-semibold text-[var(--text-primary)]">{title}</h2>
          {hint && <p className="m-0 mt-0.5 text-[12px] text-[var(--text-muted)]">{hint}</p>}
        </div>
      </div>
      {children}
    </section>
  )
}

/**
 * Where to get models first (Hugging Face for llama.cpp, the library for Ollama), the downloads they start, then every
 * model on this machine from every engine, and the settings.
 */
export function DownloadedTab() {
  const { t } = useTranslation('config')
  const [models, setModels] = useState<LocalModelEntry[] | null>(null)
  const [server, setServer] = useState<LlamaServer | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const [all, running] = await Promise.all([fetchLocalModels(), fetchServer()])
      setModels(all)
      setServer(running)
      setError(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : t('local.loadFailed'))
    }
  }, [t])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-6">
      <Section icon={<ProviderIcon provider="huggingface" size={18} />} title={t('local.hub.title')} hint={t('local.hub.hint')}>
        <HubBrowser />
      </Section>

      <Section icon={<ProviderIcon provider="ollama" size={18} />} title={t('local.pull.title')} hint={t('local.pull.hint')}>
        <OllamaPull onChanged={() => void load()} />
      </Section>

      <Section icon={<Download theme="outline" size={16} />} title={t('local.downloads.title')}>
        <DownloadsCard server={server} onChanged={() => void load()} />
      </Section>

      <Section icon={<Computer theme="outline" size={16} />} title={t('local.list.title')} hint={t('local.list.hint')}>
        {error && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{error}</p>}
        {models && <ModelList models={models} server={server} onChanged={() => void load()} empty={t('local.list.empty')} />}
      </Section>

      <LocalSettingsCard onChanged={() => void load()} />
    </div>
  )
}
