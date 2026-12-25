import { isBoardTool } from '@renderer/lib/boardTools'
import { toolCategory } from './toolDisplay'

/**
 * What a step of a run is about, for grouping and for the chips of a run's header. Coarser than a tool's category (read, edit, search,
 * bash...): the reader asks "what did it do?", and the answer is "searched the web, ran agents, wrote files", not a list of tool names.
 */
export type ToolFamily = 'memory' | 'files' | 'web' | 'browser' | 'commands' | 'board' | 'agents' | 'analysis' | 'other'

/** The order the chips of a header are drawn in: how a piece of work usually goes (recall, look, act, delegate). */
export const FAMILY_ORDER: ToolFamily[] = ['memory', 'web', 'browser', 'files', 'commands', 'board', 'agents', 'analysis', 'other']

// The tools that start or answer a sub-agent are one thing for the reader: the agent. Waiting for it, listing the agents and closing one
// are controls, with no line of their own - they are folded into the agent they are about.
const AGENT_CONTROLS = new Set(['wait_agent', 'wait', 'list_agents', 'close_agent'])
const AGENT_WORK = new Set(['agent', 'spawn_agent', 'send_agent_message', 'resume_agent'])

const WEB_TOOLS = new Set(['web_search', 'web_fetch', 'read_document_url', 'read_url'])
const FILE_TOOLS = new Set(['list_directory', 'create_directory', 'remove_file', 'get_file_metadata', 'apply_patch', 'glob', 'grep'])

/** A control over a sub-agent (wait, list, close): it draws no line, its agent's line says all there is to say. */
export function isAgentControl(name: string): boolean {
  return AGENT_CONTROLS.has(name)
}

/** The family of a tool, by its name. */
export function familyOf(name: string): ToolFamily {
  if (AGENT_WORK.has(name) || AGENT_CONTROLS.has(name)) return 'agents'
  // The browser's tools, whether the app's own or a Playwright server's (`mcp__playwright__browser_click`).
  if (name.startsWith('browser_') || name.includes('__browser_')) return 'browser'
  // The data-analysis engine's tools (phase 32): one family, so a run of them reads "Data analysis 12", not "Other 12".
  if (name.startsWith('mcp__analytics__')) return 'analysis'
  if (isBoardTool(name)) return 'board'
  if (WEB_TOOLS.has(name)) return 'web'
  if (name.startsWith('memory_') || name.startsWith('session_') || name === 'conversation_search') return 'memory'
  if (name.startsWith('notebook_') || FILE_TOOLS.has(name)) return 'files'
  if (name === 'monitor' || name.startsWith('job_')) return 'commands'
  switch (toolCategory(name)) {
    case 'bash':
      return 'commands'
    case 'read':
    case 'edit':
    case 'write':
    case 'search':
      return 'files'
    default:
      return 'other'
  }
}

type RunTool = { name: string }
type RunItem = { kind: 'tool'; tool: RunTool } | { kind: 'thinking' }

export type FamilyChip = {
  family: ToolFamily
  /** How many steps of the family: an agent counts once, however many times it was waited for. */
  count: number
  failed: number
}

export type RunSummary = {
  chips: FamilyChip[]
  /** Every failed step of the run, controls included. */
  failed: number
  thoughts: number
  /** The calls of the run (a thought is not one). */
  steps: number
}

/** What a run did, family by family. `failed` says whether a tool failed (the caller knows how a tool's status is read). */
export function summarizeRun<T extends RunItem>(items: T[], failed: (item: Extract<T, { kind: 'tool' }>) => boolean): RunSummary {
  const byFamily = new Map<ToolFamily, FamilyChip>()
  let failures = 0
  let thoughts = 0
  let steps = 0
  for (const item of items) {
    if (item.kind === 'thinking') {
      thoughts += 1
      continue
    }
    steps += 1
    const family = familyOf(item.tool.name)
    const chip = byFamily.get(family) ?? { family, count: 0, failed: 0 }
    if (!isAgentControl(item.tool.name)) chip.count += 1
    if (failed(item as Extract<T, { kind: 'tool' }>)) {
      chip.failed += 1
      failures += 1
    }
    byFamily.set(family, chip)
  }
  const chips = FAMILY_ORDER.map((family) => byFamily.get(family)).filter((chip): chip is FamilyChip => chip !== undefined && (chip.count > 0 || chip.failed > 0))
  return { chips, failed: failures, thoughts, steps }
}

/** The chips that fit a header: the first `max`, the failures first among the rest; `hidden` counts what is left out. */
export function fitChips(chips: FamilyChip[], max: number): { shown: FamilyChip[]; hidden: FamilyChip[] } {
  if (chips.length <= max) return { shown: chips, hidden: [] }
  // A chip with a failure is never hidden; the others keep their order and give way from the end.
  const keep = new Set<FamilyChip>(chips.filter((chip) => chip.failed > 0).slice(0, max))
  for (const chip of chips) {
    if (keep.size >= max) break
    keep.add(chip)
  }
  return { shown: chips.filter((chip) => keep.has(chip)), hidden: chips.filter((chip) => !keep.has(chip)) }
}
