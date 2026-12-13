import type { ToolUseBlock } from '@renderer/api/types'

// The calls that run a command: the host's two shells, and a command the person let out of the sandbox.
const SHELL_TOOLS = new Set(['bash', 'powershell', 'run_outside_sandbox'])

export function isShellTool(name: string): boolean {
  return SHELL_TOOLS.has(name)
}

/** The command a shell call runs: the shells name it `command`, the way out of the sandbox `script`. */
export function shellCommand(input: Record<string, unknown>): string {
  const command = input.command ?? input.script
  return typeof command === 'string' ? command : ''
}

/** The language of a shell call's command, which its colours follow. */
export function shellLanguage(tool: Pick<ToolUseBlock, 'name' | 'input'>): 'bash' | 'powershell' {
  return tool.name === 'powershell' || tool.input.shell === 'powershell' ? 'powershell' : 'bash'
}
