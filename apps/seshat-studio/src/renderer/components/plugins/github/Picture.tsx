// A GitHub account's picture, or its first letter when there is none or it cannot be loaded.
import { useState } from 'react'

export function Picture({ url, name, className }: { url?: string; name: string; className: string }) {
  const [broken, setBroken] = useState<string | null>(null)
  if (url && broken !== url) {
    return <img src={url} alt="" onError={() => setBroken(url)} className={`${className} shrink-0 rounded-full`} />
  }
  return (
    <span aria-hidden="true" className={`${className} flex shrink-0 items-center justify-center rounded-full bg-[var(--surface-muted)] text-[13px] font-bold text-[var(--text-secondary)]`}>
      {name.trim().charAt(0).toUpperCase()}
    </span>
  )
}
