// What a role's model is chosen from (29.1). A role keeps a model's name only: the host puts it on the provider in use,
// so a name of another provider would fail the role's turn.
import type { ProviderModel, ProviderSetting } from '@renderer/api/types'
import { isChatProviderUsable } from '@renderer/lib/chatProviders'

/** The provider a woken role answers with: the default one, else the first that can answer. */
export function providerInUse(providers: ProviderSetting[]): ProviderSetting | undefined {
  return providers.find((provider) => provider.is_default) ?? providers.find(isChatProviderUsable)
}

export type ModelRow = {
  id: string
  name: string
  /** The context window in tokens; 0 when it is not known. */
  context: number
  /** The role's model, when the provider in use does not list it. */
  unlisted?: boolean
}

/**
 * The models to list for what is typed: those whose name or id holds every word. The role's own model comes first when
 * the provider does not list it, so that it is seen and can be changed.
 */
export function modelRows(models: ProviderModel[], chosen: string | null | undefined, typed: string): ModelRow[] {
  const rows: ModelRow[] = models.map((model) => ({
    id: model.model_id,
    name: model.display_name || model.model_id,
    context: model.context_window,
  }))
  if (chosen && !rows.some((row) => row.id === chosen)) rows.unshift({ id: chosen, name: chosen, context: 0, unlisted: true })
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean)
  return rows.filter((row) => {
    const text = `${row.name} ${row.id}`.toLowerCase()
    return words.every((word) => text.includes(word))
  })
}

/** A context window in a few characters: 128000 is "128k", 1048576 is "1M". */
export function contextSize(tokens: number): string {
  if (tokens <= 0) return ''
  if (tokens >= 1_000_000) return `${Math.round(tokens / 100_000) / 10}M`
  return `${Math.round(tokens / 1000)}k`
}
