// What a list to choose from shows for what is typed.

export type Choice = {
  id: string
  label: string
  /** Short words after the label, such as "default". */
  tags?: string[]
}

/** The choices whose label holds every word typed, in their own order. */
export function matching(choices: readonly Choice[], typed: string): Choice[] {
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean)
  if (!words.length) return [...choices]
  return choices.filter((choice) => {
    const label = choice.label.toLowerCase()
    return words.every((word) => label.includes(word))
  })
}

/** Where the highlight goes from `from` in a list of `count`, `step` places further, round the ends. */
export function stepped(from: number, step: number, count: number): number {
  if (count <= 0) return 0
  return (((from + step) % count) + count) % count
}
