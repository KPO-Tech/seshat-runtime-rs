import type { Fit, Gpu, HubVariant } from './localTypes'

/** A size in bytes, as a person reads it: `2.4 GB`. */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return '-'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit += 1
  }
  return `${value >= 100 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`
}

/** `168237` as `168k`. */
export function formatCount(count: number): string {
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1)}M`
  if (count >= 1000) return `${Math.round(count / 1000)}k`
  return String(count)
}

/** `owner/name` to its two parts. */
export function splitRepo(id: string): { owner: string; name: string } {
  const [owner, ...rest] = id.split('/')
  return { owner: owner ?? '', name: rest.join('/') || id }
}

export type Verdict = 'gpu' | 'mixed' | 'cpu' | 'tooBig'

/**
 * Where a model would run, in one word. All on the card when it fits the card's free memory; split between the card and the
 * RAM when the card is too small but the RAM is enough; on the processor alone when there is no card to read; too big otherwise.
 */
export function verdictOf(variant: Pick<HubVariant, 'fit' | 'gpu_fit'>, gpus: Gpu[]): Verdict {
  const ramOk = (fit: Fit) => fit !== 'too_big'
  if (variant.gpu_fit === 'fits') return 'gpu'
  if (variant.gpu_fit != null && ramOk(variant.fit)) return 'mixed'
  if (variant.gpu_fit == null && gpus.length === 0 && ramOk(variant.fit)) return 'cpu'
  if (ramOk(variant.fit)) return 'cpu'
  return 'tooBig'
}
