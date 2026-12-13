import type { StreamingBlock } from '@renderer/stores/session'

// The questions the person answered. The stream draws its own copy of the blocks at every event, which still holds the
// question just answered: without this, the panel came back and stayed until the turn ended (seen with the access card,
// whose block no tool result ever closes).
const answered = new Set<string>()

export function markPromptAnswered(promptId: string) {
  answered.add(promptId)
}

export function isPromptAnswered(promptId: string): boolean {
  return answered.has(promptId)
}

/**
 * `blocks` without the questions already answered: where the one shown is, the next that waits behind it takes its
 * place. The same objects where nothing changed.
 */
export function withoutAnsweredPrompts(blocks: StreamingBlock[]): StreamingBlock[] {
  if (answered.size === 0) return blocks
  return blocks.map((block) => {
    if (block.type !== 'tool_use' || !block._prompt || !answered.has(block._prompt.promptId)) return block
    const [next, ...rest] = (block._later ?? []).filter((prompt) => !answered.has(prompt.promptId))
    return { ...block, _prompt: next, _later: rest.length > 0 ? rest : undefined }
  })
}
