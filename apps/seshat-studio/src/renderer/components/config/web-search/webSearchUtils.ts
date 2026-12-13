import type { TFunction } from 'i18next'
import type { ModelRef, ProviderSetting } from '@renderer/api/types'
import { sendsMemoriesAway } from '../../settings/embeddingSettings'
import type { DomainCategory, SearchProviderConfig, WebSearchForm, WebSearchSettings } from './webSearchTypes'

export function settingsToForm(settings: WebSearchSettings): WebSearchForm {
  return {
    enabled: settings.enabled,
    allow_env_fallback: settings.allow_env_fallback,
    max_queries_per_day: settings.max_queries_per_day,
    semantic_rerank: settings.semantic_rerank ?? false
  }
}

/** Whether web search rests only on the keyless sources (Wikipedia, DuckDuckGo's instant answers, Stack Overflow, Hacker News): not a search of the whole web. */
export function searchIsKeylessOnly(ready: SearchProviderConfig[]): boolean {
  return ready.length > 0 && ready.every((provider) => provider.provider === 'keyless')
}

export function allCatalogDomains(categories: DomainCategory[]) {
  const domains = new Set<string>()
  categories.forEach((category) => category.domains.forEach((domain) => domains.add(domain)))
  return domains
}

export function initialActiveDomains(settings: WebSearchSettings, categories: DomainCategory[]) {
  const allDomains = allCatalogDomains(categories)
  const allowedDomains = settings.allowed_domains ?? []
  return allowedDomains.length > 0 ? new Set(allowedDomains) : allDomains
}

export function domainsToAllowedList(activeDomains: Set<string>, catalogDomains: Set<string>) {
  return activeDomains.size >= catalogDomains.size ? [] : Array.from(activeDomains).sort()
}

export function providerStatus(provider: SearchProviderConfig, t: TFunction) {
  if (!provider.enabled) return { label: t('config:webSearch.webSearchUtils.disabled'), tone: 'muted' as const }
  if (provider.requires_api_key && !provider.has_api_key) return { label: t('config:webSearch.webSearchUtils.missingKey'), tone: 'warn' as const }
  if (provider.requires_base_url && !provider.base_url && !provider.default_base_url) return { label: t('config:webSearch.webSearchUtils.missingUrl'), tone: 'warn' as const }
  return { label: t('config:webSearch.webSearchUtils.ready'), tone: 'success' as const }
}


/**
 * What the toggle "order results by meaning" needs the person to know once it is on: that there is no embedding model to do it
 * (the order stays as the search found it), or that the question and the results' short texts leave this machine for a provider.
 */
export function semanticRerankNotice(
  enabled: boolean,
  embedding: ModelRef | null | undefined,
  providers: ProviderSetting[]
): { kind: 'none' } | { kind: 'remote'; name: string } | null {
  if (!enabled) return null
  if (!embedding) return { kind: 'none' }
  const provider = providers.find((entry) => entry.id === embedding.provider)
  return sendsMemoriesAway(provider) ? { kind: 'remote', name: provider?.name ?? embedding.provider } : null
}
