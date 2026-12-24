// Analytics (phase 32): what a step of the analysis says of itself in the chat, in a few words: "Importing patients.csv", not "Mcp Analytics Import Files".
import type { TFunction } from 'i18next'
import type { ToolUseBlock } from '@renderer/api/types'
import { i18n } from '@renderer/i18n'

export const ANALYTICS_TOOL_PREFIX = 'mcp__analytics__'

const text = (value: unknown): string => (typeof value === 'string' ? value.trim() : '')
const baseName = (path: string): string => path.split(/[\\/]/).filter(Boolean).pop() ?? path

function importedFiles(input: Record<string, unknown>): string[] {
  const files = Array.isArray(input.files) ? input.files : []
  return files.map((file) => baseName(text((file as { path?: unknown })?.path))).filter(Boolean)
}

const K = 'chat:chat.analytics.'

/** The line of an analytics step (in the language of the page), or null for a tool that is not one. */
export function analyticsStepLabel(tool: Pick<ToolUseBlock, 'name' | 'input'>, t: TFunction = i18n.t.bind(i18n)): string | null {
  if (!tool.name.startsWith(ANALYTICS_TOOL_PREFIX)) return null
  const input = tool.input ?? {}
  const say = (key: string, values?: Record<string, unknown>): string => t(`${K}${key}`, values) as string
  switch (tool.name.slice(ANALYTICS_TOOL_PREFIX.length)) {
    case 'open_project': {
      const folder = baseName(text(input.folder))
      return folder ? say('openProject', { folder }) : say('openProjectBare')
    }
    case 'import_files': {
      const names = importedFiles(input)
      if (names.length === 0) return say('importFiles')
      const more = names.length > 2 ? say('importMore', { count: names.length - 2 }) : ''
      return say('importNames', { names: names.slice(0, 2).join(', ') }) + more
    }
    case 'describe': {
      const table = text(input.table)
      return table ? say('profileTable', { table }) : say('describe')
    }
    case 'sample': {
      const source = text(input.source)
      return source ? say('sampleOf', { source }) : say('sample')
    }
    case 'chart': {
      const title = text(input.title)
      return title ? say('chartTitled', { title }) : say('chart')
    }
    case 'dashboard':
      // Without a change it only reads the layout.
      return say(['tiles', 'remove', 'replace', 'title'].some((key) => input[key] !== undefined) ? 'dashboard' : 'dashboardRead')
    case 'remember':
      return say('remember')
    case 'profile': {
      const table = text(input.table)
      return table ? say('profileTable', { table }) : say('profile')
    }
    case 'mark_sensitive': {
      const columns = Array.isArray(input.columns) ? input.columns.length : 0
      return columns > 0 ? say('markedColumns', { count: columns }) : say('markSensitive')
    }
    case 'query': {
      const title = text(input.title)
      return title ? say('queryTitled', { title }) : say('query')
    }
    case 'list_results':
      return say('listResults')
    case 'create_report': {
      const title = text(input.title)
      return title ? say('report', { title }) : say('reportBare')
    }
    default:
      return null
  }
}

/** "1 row", "12 rows" (or "1 ligne", "12 lignes"). */
export function rowsPhrase(count: number, t: TFunction = i18n.t.bind(i18n)): string {
  return t(`${K}rows`, { count }) as string
}
