import type { ModelRef, ProviderSetting } from '@renderer/api/types'

// What the memory search by meaning (phase 20.3) asks of its settings card, as pure functions so that it is tested with no window.

/** Whether an address is on this machine: nothing of the memories leaves it when the embedder runs there. */
export function isLocalAddress(baseUrl: string): boolean {
  try {
    const host = new URL(baseUrl).hostname.toLowerCase()
    return host === 'localhost' || host === '127.0.0.1' || host === '[::1]' || host === '::1' || host.endsWith('.localhost')
  } catch {
    return false
  }
}

/** The providers an embedding model can be asked of: a local Ollama, and the ones that can answer (a key, or a connection that was checked). A sign-in account (ChatGPT) has no embeddings. */
export function embeddingProviders(providers: ProviderSetting[]): ProviderSetting[] {
  return providers.filter((provider) => {
    if (provider.auth_kind === 'oauth') return false
    if (provider.provider === 'ollama') return true
    return provider.has_api_key || provider.connection_status === 'ready'
  })
}

const LOCAL_SUGGESTIONS = ['bge-m3', 'qwen3-embedding:0.6b', 'embeddinggemma', 'nomic-embed-text']
const HOSTED_SUGGESTIONS = ['text-embedding-3-small', 'text-embedding-3-large', 'embedding-3']

/** Embedding models worth proposing for a provider (the field stays free: a provider has its own). */
export function embeddingSuggestions(provider: ProviderSetting | undefined): string[] {
  if (!provider) return []
  return provider.provider === 'ollama' || isLocalAddress(provider.base_url) ? LOCAL_SUGGESTIONS : HOSTED_SUGGESTIONS
}

/** Whether the memories' text leaves this machine for that provider. */
export function sendsMemoriesAway(provider: ProviderSetting | undefined): boolean {
  return provider !== undefined && provider.provider !== 'ollama' && !isLocalAddress(provider.base_url)
}

/** The choice a card holds: the provider's id and the model's name, trimmed, or null when either is missing. */
export function embeddingChoice(providerId: string, model: string): ModelRef | null {
  const provider = providerId.trim()
  const name = model.trim()
  return provider && name ? { provider, model: name } : null
}
