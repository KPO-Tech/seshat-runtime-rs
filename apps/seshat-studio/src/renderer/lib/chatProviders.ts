import type { ProviderSetting } from '@renderer/api/types'

/**
 * Whether a provider is offered in the chat now: the person left it on (`in_chat`), and it can answer (a local one, a
 * signed-in account, or a key or a connection that was checked).
 */
export function isChatProviderUsable(provider: ProviderSetting): boolean {
  if (provider.in_chat === false) return false
  if (provider.provider === 'ollama') return true
  if (provider.auth_kind === 'oauth') return provider.connection_status === 'connected'
  return provider.has_api_key || provider.connection_status === 'ready'
}
