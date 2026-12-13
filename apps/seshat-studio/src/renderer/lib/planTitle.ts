// The name a plan is shown under. The slug the model gives is a file name (no accents, no capitals: "etude-faisabilite-ia-agriculture"),
// so the plan's own first heading is preferred when it has one; the slug, made readable, is the fallback.

/** The first Markdown heading of a plan's text, without its marks, or `''` when there is none. */
export function headingOf(content: string | undefined): string {
  for (const line of (content ?? '').split('\n')) {
    const match = /^\s{0,3}#{1,3}\s+(.+?)\s*#*\s*$/.exec(line)
    if (match) return match[1].replace(/[*_`]/g, '').trim()
    if (line.trim()) return ''
  }
  return ''
}

/** A slug made readable: dashes to spaces, each word capitalised. */
export function humanizeSlug(slug: string): string {
  return slug.replace(/-/g, ' ').replace(/\b\w/g, (c) => c.toUpperCase())
}

/** The plan's title: its first heading, else its readable slug. */
export function planTitle(plan: { slug: string; content?: string }): string {
  return headingOf(plan.content) || humanizeSlug(plan.slug)
}
