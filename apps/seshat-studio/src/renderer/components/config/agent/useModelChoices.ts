import { useEffect, useMemo, useState } from 'react'
import type { ProviderModel } from '@renderer/api/types'
import { fetchProviderModels, useProviders } from '@renderer/hooks/useProviders'
import { isChatProviderUsable } from '@renderer/lib/chatProviders'
import { useProvidersStore } from '@renderer/stores/providers'
import type { SelectOption } from '@renderer/components/settings/kit'
import { choiceValue } from './agentSettings'

/** Every model of every provider the person can chat with, as select options ("Provider - Model"), and whether some are still loading. */
export function useModelChoices(): { options: SelectOption[]; loading: boolean } {
  useProviders()
  const providers = useProvidersStore((state) => state.providers)
  const version = useProvidersStore((state) => state.version)
  const [models, setModels] = useState<Record<string, ProviderModel[]>>({})
  const usable = useMemo(() => providers.filter(isChatProviderUsable), [providers])

  useEffect(() => {
    // The providers changed: what was read before is stale.
    setModels({})
  }, [version])

  useEffect(() => {
    let cancelled = false
    for (const provider of usable.filter((entry) => models[entry.id] === undefined)) {
      fetchProviderModels(provider.id)
        .then((list) => !cancelled && setModels((current) => ({ ...current, [provider.id]: list })))
        .catch(() => !cancelled && setModels((current) => ({ ...current, [provider.id]: [] })))
    }
    return () => {
      cancelled = true
    }
  }, [usable, models])

  const options = useMemo<SelectOption[]>(
    () =>
      usable.flatMap((provider) =>
        (models[provider.id] ?? []).map((model) => ({
          value: choiceValue({ provider: provider.id, model: model.model_id }),
          label: `${provider.name} - ${model.display_name || model.model_id}`
        }))
      ),
    [usable, models]
  )
  return { options, loading: usable.some((provider) => models[provider.id] === undefined) }
}
