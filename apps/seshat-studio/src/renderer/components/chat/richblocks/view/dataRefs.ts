// A rich block may name numbers it does not hold: `data("r_3", "cout")`. Who supplies them is set by the app (the analytics edition reads them
// from the host's stored results), so this folder knows nothing of analytics. The program is rewritten with the numbers before it is parsed.
export type DataRefResolver = {
  /** Whether the program names references this resolver knows. */
  has: (code: string) => boolean
  /** The program with every reference replaced by its numbers; rejects when one cannot be read. */
  resolve: (code: string) => Promise<string>
}

let resolver: DataRefResolver | null = null

export function setDataRefResolver(next: DataRefResolver | null): void {
  resolver = next
}

export function getDataRefResolver(): DataRefResolver | null {
  return resolver
}
