// The files changed during a turn, for the list shown under its answer: those the agent wrote or edited, and those its
// commands and sub-agents changed, which the host notes with their calls (25.4).
import type { ChangeKind } from './folderChanges'
import { editedChange, writtenChange } from './lineDiff'
import { toolFilePath } from './toolFilePath'
import { byTurnEnd } from './turns'

export type ChangedFile = {
  /** Path as the call gave it: from the conversation's folder, or whole. */
  path: string
  name: string
  status: 'created' | 'modified' | 'deleted'
  linesAdded: number
  linesRemoved: number
}

/** One file a command changed, from the folder. */
export type CallFile = { path: string; kind: ChangeKind }

// Same tool names as the write and edit categories of components/chat/tools/toolDisplay.tsx.
export const WRITE_TOOLS = new Set(['write', 'file_write', 'write_file'])
export const EDIT_TOOLS = new Set(['edit', 'file_edit', 'edit_file'])

type ToolBlock = {
  type: 'tool_use'
  id: string
  name: string
  input: Record<string, unknown>
  _result?: { content?: string; isError: boolean; metadata?: Record<string, unknown> }
}

type MessageLike = { role: string; content: ReadonlyArray<{ type: string }> }

function baseName(path: string): string {
  return path.split(/[/\\]/).filter(Boolean).pop() ?? path
}

function isToolBlock(block: { type: string }): block is ToolBlock {
  return block.type === 'tool_use'
}

const KINDS: ReadonlySet<string> = new Set<ChangeKind>(['new', 'modified', 'removed', 'renamed'])

/** The files a call changed, as its result says them (`metadata.changed_files`). */
export function callFiles(metadata: Record<string, unknown> | undefined): CallFile[] {
  const said = metadata?.changed_files
  if (!Array.isArray(said)) return []
  return said.filter((file): file is CallFile => typeof file?.path === 'string' && file.path !== '' && KINDS.has(file.kind))
}

const STATUS: Record<ChangeKind, ChangedFile['status']> = { new: 'created', modified: 'modified', renamed: 'modified', removed: 'deleted' }

// One file however it was named: a command names it from the folder, a file tool may give its whole path.
const plain = (path: string) => path.replaceAll('\\', '/').replace(/^(\.\/)+/, '')
const whole = (path: string) => /^([a-z]:)?\//i.test(path)
function sameFile(a: string, b: string): boolean {
  const [x, y] = [plain(a), plain(b)]
  if (x === y) return true
  const [long, short] = x.length > y.length ? [x, y] : [y, x]
  return whole(long) && !whole(short) && long.endsWith(`/${short}`)
}

/** The files changed by the tool calls of these messages, in the order they were first touched, one entry per file. */
export function collectChangedFiles(messages: readonly MessageLike[]): ChangedFile[] {
  const files: ChangedFile[] = []
  const change = (path: string, status: ChangedFile['status'], added = 0, removed = 0) => {
    const at = files.findIndex((file) => sameFile(file.path, path))
    if (at < 0) {
      files.push({ path, name: baseName(path), status, linesAdded: added, linesRemoved: removed })
      return
    }
    const file = files[at]
    // Made then removed during the turn: nothing is left of it.
    if (status === 'deleted' && file.status === 'created') {
      files.splice(at, 1)
      return
    }
    // A file the agent created and then edited is still one it created; one removed and made again was changed.
    const now = status === 'deleted' ? 'deleted' : file.status === 'created' ? 'created' : file.status === 'deleted' ? 'modified' : status
    files[at] = { ...file, status: now, linesAdded: file.linesAdded + added, linesRemoved: file.linesRemoved + removed }
  }
  for (const message of messages) {
    for (const block of message.content) {
      // A call without a result is still running or never finished.
      if (!isToolBlock(block) || !block._result) continue
      const isWrite = WRITE_TOOLS.has(block.name)
      if (isWrite || EDIT_TOOLS.has(block.name)) {
        // A file tool with an error changed nothing.
        const path = block._result.isError ? '' : toolFilePath(block.input)
        if (!path) continue
        const done = (isWrite ? writtenChange : editedChange)(block.input, block._result.content ?? '')
        change(path, done.created ? 'created' : 'modified', done.linesAdded, done.linesRemoved)
      } else {
        // A command that failed may have changed files all the same.
        for (const file of callFiles(block._result.metadata)) change(file.path, STATUS[file.kind])
      }
    }
  }
  return files
}

/** For each message that ends a turn, the files changed during that whole turn. The key is the message index. */
export function changedFilesByTurnEnd(messages: readonly MessageLike[], streaming: boolean): Map<number, ChangedFile[]> {
  return byTurnEnd(messages, streaming, collectChangedFiles)
}

const DELIVERED = [/\.(pptx?|docx?|xlsx?|pdf)$/i, /\.html?$/i, /\.(md|csv|png|jpe?g)$/i]
const BY_THE_WAY = /(^|[/\\])(backup|node_modules|\.[^/\\]+)[/\\]|\.(log|svg|json|lock)$/i

/** The files a person is likely to want first: documents, then pages, then notes, data and pictures, then the rest; working files last. */
export function mostWantedFirst(files: readonly ChangedFile[]): ChangedFile[] {
  const rank = (file: ChangedFile) => {
    if (file.status === 'deleted') return DELIVERED.length + 2
    if (BY_THE_WAY.test(file.path)) return DELIVERED.length + 1
    const at = DELIVERED.findIndex((kind) => kind.test(file.path))
    return at < 0 ? DELIVERED.length : at
  }
  return [...files].sort((a, b) => rank(a) - rank(b))
}
