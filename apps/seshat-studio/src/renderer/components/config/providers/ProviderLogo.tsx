import { BrandIcon } from '@renderer/components/plugins/catalog/BrandIcon'
import { ProviderIcon } from '@renderer/components/ui/ProviderIcon'

// A provider whose mark is in the connector catalogue and not in the providers' set.
const BRAND_OF_PROVIDER: Record<string, string> = { huggingface: 'huggingface' }

/** The logo of a provider: its real brand mark (ui/providerMarks.ts), else a catalogue brand mark, else the icon drawn for it. */
export function ProviderLogo({ provider, name, size = 48 }: { provider: string; name: string; size?: number }) {
  const brand = BRAND_OF_PROVIDER[provider.toLowerCase()]
  if (brand) return <BrandIcon brand={brand} title={name} size={size} />
  return <ProviderIcon provider={provider} size={size} className="shrink-0" />
}
