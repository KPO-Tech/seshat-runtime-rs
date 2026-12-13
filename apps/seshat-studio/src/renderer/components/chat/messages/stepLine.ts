import { basename } from '../tools/helpers'
import { toolStatus } from '../tools/quietGroupPhrase'
import { toolLabel, toolSnippet } from '../tools/toolDisplay'
import { thinkingPreview } from './thinkingPreview'
import type { FoldedToolItem } from './turns'

/** The line of a folded run while it works: the thought being written, or the last call and what it is on. */
export type StepLine =
  | { kind: 'thinking'; detail: string }
  | { kind: 'tool'; name: string; label: string; detail: string; running: boolean }

/** What a call is on, from the first of these arguments it has. */
const SUBJECTS = ['description', 'command', 'file_path', 'path', 'pattern', 'query', 'url']

function subject(input: Record<string, unknown>): string {
  for (const key of SUBJECTS) {
    const value = input[key]
    if (typeof value !== 'string' || !value.trim()) continue
    return key === 'file_path' || key === 'path' ? basename(value) : value.replace(/\s+/g, ' ').trim()
  }
  return ''
}

export function stepLine(item: FoldedToolItem): StepLine {
  if (item.kind === 'thinking') return { kind: 'thinking', detail: thinkingPreview(item.thinking) }
  const { tool } = item
  const status = toolStatus(tool)
  return {
    kind: 'tool',
    name: tool.name,
    label: toolLabel(tool.name),
    detail: toolSnippet(tool) || subject(tool.input),
    running: status === 'running' || status === 'pending'
  }
}
