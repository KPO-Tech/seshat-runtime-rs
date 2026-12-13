import type { Message, ToolUseBlock } from '@renderer/api/types'
import type { StreamingBlock } from '@renderer/stores/session'
import { breaksGroup } from '../tools/quietGroupPhrase'
import { isAgentTool, isGroupable } from '../tools/toolDisplay'
import { familyOf, isAgentControl } from '../tools/families'

export type QuietGroupItem =
  | { kind: 'tool'; tool: ToolUseBlock }
  | { kind: 'thinking'; thinkingId: string; thinking: string }

export type RenderItem =
  | { kind: 'block'; block: Message['content'][number] | StreamingBlock; index: number }
  | { kind: 'agent-group'; tools: ToolUseBlock[] }
  | { kind: 'quiet-group'; items: QuietGroupItem[] }

// A tool_use block from either a persisted Message's content (ContentBlock)
// or the live streaming state (StreamingBlock) - structurally identical
// where it matters (id/name/input/_status/_result/...) so the same grouping
// logic (and the same QuietToolGroup timeline) works for both a finished
// message and a sub-agent's still-streaming activity feed (see
// SubagentPanel.tsx, the other caller of groupBlocks).
export type GroupableBlock = Message['content'][number] | StreamingBlock

// messageId is only used to build the same `${messageId}-thinking-${index}`
// id a top-level ThinkingBlock would use for this position, so expansion
// state stays keyed consistently whether a thinking block ends up folded
// into a group or rendered standalone.
/** Whether a call is a step of a run: any call that is not waiting for an answer and does not show its own result in place. */
function joinsRun(block: ToolUseBlock): boolean {
  return (isGroupable(block.name) || familyOf(block.name) === 'web' || isAgentTool(block.name) || isAgentControl(block.name)) && !breaksGroup(block)
}

/** Whether, from the agent call at `at`, the steps go on with something that is not an agent (a web call, a command, a wait...). */
function runContinuesBeyondAgents(blocks: GroupableBlock[], at: number): boolean {
  let k = at
  while (k < blocks.length) {
    const block = blocks[k]
    if (block.type === 'thinking') {
      k++
      continue
    }
    if (block.type !== 'tool_use') return false
    if (!isAgentTool(block.name)) return joinsRun(block)
    k++
  }
  return false
}

export function groupBlocks(blocks: GroupableBlock[], messageId: string): RenderItem[] {
  const items: RenderItem[] = []
  let i = 0
  while (i < blocks.length) {
    const block = blocks[i]

    // Agents with nothing but agents beside them are cards in a row; mixed with other steps they are part of the run (below).
    if (block.type === 'tool_use' && isAgentTool(block.name) && !runContinuesBeyondAgents(blocks, i)) {
      const group: ToolUseBlock[] = [block]
      let j = i + 1
      while (
        j < blocks.length &&
        blocks[j].type === 'tool_use' &&
        isAgentTool((blocks[j] as ToolUseBlock).name)
      ) {
        group.push(blocks[j] as ToolUseBlock)
        j++
      }
      items.push({ kind: 'agent-group', tools: group })
      i = j
      continue
    }

    if (block.type === 'tool_use' && joinsRun(block)) {
      const group: ToolUseBlock[] = [block]
      let j = i + 1
      while (true) {
        // A `thinking` block sitting between two groupable tool calls is
        // silent reasoning, not a message to the user - it doesn't end the
        // run any more than the tool calls themselves do. Skip over a run
        // of them (there can be more than one) to see if another groupable
        // tool follows; if not, leave j where it was and let them render as
        // normal standalone ThinkingBlocks after the group.
        let k = j
        while (k < blocks.length && blocks[k].type === 'thinking') k++
        if (k < blocks.length && blocks[k].type === 'tool_use' && joinsRun(blocks[k] as ToolUseBlock)) {
          group.push(blocks[k] as ToolUseBlock)
          j = k + 1
          continue
        }
        break
      }
      // A lone tool (nothing simultaneous next to it - just text before or
      // after) gets the full standalone card via the normal 'block' path
      // below, not a quiet-group timeline. Grouping is only
      // useful once there are 2+ tools running back-to-back with no text
      // separating them.
      if (group.length > 1) {
        // A thought with nothing after it yet is the step at work: it belongs to the run, whose line shows it.
        if (blocks.slice(j).every((b) => b.type === 'thinking')) j = blocks.length
        const groupItems: QuietGroupItem[] = []
        for (let idx = i; idx < j; idx++) {
          const b = blocks[idx]
          if (b.type === 'tool_use') groupItems.push({ kind: 'tool', tool: b })
          else if (b.type === 'thinking') {
            groupItems.push({ kind: 'thinking', thinkingId: `${messageId}-thinking-${idx}`, thinking: b.thinking })
          }
        }
        items.push({ kind: 'quiet-group', items: groupItems })
        i = j
        continue
      }
    }

    items.push({ kind: 'block', block, index: i })
    i++
  }
  return items
}

