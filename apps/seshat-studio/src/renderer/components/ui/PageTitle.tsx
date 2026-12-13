import type { ReactNode } from 'react'

/**
 * The title of a page (Projects, Skills, Plugins, a Settings page): the page's name with a short mark under it, in the
 * theme's mark colour, as in the calm layout the owner chose (14.9d3n).
 */
export function PageTitle({ children }: { children: ReactNode }) {
  return (
    <h1 className="m-0 flex flex-col gap-1.5 text-[22px] font-semibold leading-tight text-[var(--text-primary)]">
      <span>{children}</span>
      <span aria-hidden="true" className="block h-[2px] w-8 rounded-full bg-[var(--accent-mark)]" />
    </h1>
  )
}
