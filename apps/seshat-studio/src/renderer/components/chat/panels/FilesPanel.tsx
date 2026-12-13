// The files of a conversation's folder (25.2), as the person's editor shows them: the tree on the left, its changes in
// colour, the file on the right with what changed beside its lines. A repository is compared with its last commit;
// a folder without one shows its files and no change, as the editor does. One line at the top holds what there is to
// say, as an icon, and the file's buttons.
import { useEffect, useMemo, useRef, useState } from 'react'
import { FileText, MenuFold, MenuUnfold, Refresh } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import type { Message, Session, ToolUseBlock } from '@renderer/api/types'
import { useStreamingTools } from '@renderer/components/chat/state/useStreamingTools'
import { isFileTool } from '@renderer/components/chat/tools/toolDisplay'
import type { Decoration } from '@renderer/components/files/decoration'
import { FileTreeView } from '@renderer/components/files/FileTreeView'
import { localFileSource, type FileSource } from '@renderer/components/files/fileSource'
import { TreeColumn } from '@renderer/components/files/TreeColumn'
import { WindowCloseIcon, WindowMaximizeIcon } from '@renderer/components/ui/WindowControlIcon'
import { useFolderChanges } from '@renderer/hooks/useFolderChanges'
import { LETTER_OF, markedPaths, pathInFolder, pathOnDisk, TONE_OF, withRemoved, type PathChange } from '@renderer/lib/folderChanges'
import { gitFolder } from '@renderer/lib/gitFolder'
import { toolFilePath } from '@renderer/lib/toolFilePath'
import { useProjectsStore } from '@renderer/stores/projects'
import { useSessionStore } from '@renderer/stores/session'
import { ChangedFileView } from './ChangedFileView'
import { useFilesPrefs } from './filesPrefs'
import { GitState } from './GitState'

const EMPTY_MESSAGES: Message[] = []
const NO_CHANGES: PathChange[] = []

const ICON_BUTTON = 'flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-[6px] border-0 bg-transparent text-app-text-secondary hover:bg-[var(--surface-hover)] hover:text-app-text'

type Props = {
  sessionId: string
  /** The call of a file tool whose file is shown, and the path of one an answer points at. */
  focusToolId?: string
  focusPath?: string
  /** Changes each time a file is asked for, the same one included. */
  focusSeq?: number
  isMaximized: boolean
  onClose: () => void
  onToggleMaximize: () => void
}

/** The folder of the conversation, asked of the host when the conversation began in this window and is not told yet. */
function useSessionFolder(sessionId: string): string | undefined {
  const folder = useSessionStore((s) => gitFolder(s.sessions.find((item) => item.id === sessionId)))
  // With each tool that ends: a new conversation's folder exists by then.
  const calls = useStreamingTools(sessionId).filter((block) => block._result).length
  useEffect(() => {
    if (folder || !sessionId) return
    let current = true
    api.get<Session>(`/sessions/${sessionId}`)
      .then((detail) => {
        if (current) useSessionStore.getState().updateSession(sessionId, { workspacePath: detail.workspace_path, projectPath: detail.project_path })
      })
      .catch(() => undefined)
    return () => {
      current = false
    }
  }, [folder, sessionId, calls])
  return folder
}

export function FilesPanel({ sessionId, focusToolId, focusPath, focusSeq, isMaximized, onClose, onToggleMaximize }: Props) {
  const { t } = useTranslation('files')
  const folder = useSessionFolder(sessionId)
  const messages = useSessionStore((s) => s.sessions.find((item) => item.id === sessionId)?.messages ?? EMPTY_MESSAGES)
  const streaming = useStreamingTools(sessionId)
  const treeShown = useFilesPrefs((state) => state.treeShown)
  const showTree = useFilesPrefs((state) => state.showTree)
  const treeWidth = useFilesPrefs((state) => state.treeWidth)
  const setTreeWidth = useFilesPrefs((state) => state.setTreeWidth)
  const wrap = useFilesPrefs((state) => state.wrap)
  const setWrap = useFilesPrefs((state) => state.setWrap)
  const [selected, setSelected] = useState<string | null>(null)
  const [differences, setDifferences] = useState(false)
  // Where the file shown draws its buttons.
  const [toolbar, setToolbar] = useState<HTMLElement | null>(null)

  // A tool that ends may have changed a file; a turn that ends moves its calls into the messages.
  const revision = `${messages.length}.${streaming.filter((block) => block._result).length}`
  const { changes, error, version, refresh } = useFolderChanges(folder, revision)
  const compared = changes?.state === 'repository'

  // The conversation's project, which can be proposed to follow its changes when it has no repository (25.5).
  const projectPath = useSessionStore((s) => s.sessions.find((item) => item.id === sessionId)?.projectPath)
  const projectId = useProjectsStore((s) => s.projects.find((project) => project.path === projectPath)?.id)
  const unfollowed = changes?.state === 'no_repository' && projectPath !== undefined && projectId === undefined
  useEffect(() => {
    // The list of projects is read once the page needs it.
    if (unfollowed) void useProjectsStore.getState().load().catch(() => undefined)
  }, [unfollowed])

  const list = changes?.files ?? NO_CHANGES
  const marked = useMemo(() => markedPaths(folder ?? '', list), [folder, list])

  // The tree reads the disk, and names with it the files that were removed. The source stays the same while the folder
  // does, so that the tree keeps what is open; it is read again when the changes do.
  const latest = useRef(list)
  latest.current = list
  const source = useMemo<FileSource | null>(() => {
    if (!folder) return null
    const disk = localFileSource(folder)
    return {
      ...disk,
      list: async (path) => {
        const at = path === folder ? '' : (pathInFolder(folder, path) ?? '')
        try {
          return withRemoved(await disk.list(path), at, latest.current, folder)
        } catch (failed) {
          // A folder removed with its files is only in the list of changes.
          const gone = withRemoved([], at, latest.current, folder)
          if (gone.length === 0) throw failed
          return gone
        }
      },
    }
  }, [folder])
  const [treeRead, setTreeRead] = useState(0)
  useEffect(() => setTreeRead((count) => count + 1), [list, version])

  // A file asked for from the chat: a tool's row, the card under an answer, a path an answer names.
  const asked = useMemo(() => {
    if (focusPath) return focusPath
    if (!focusToolId) return ''
    const blocks = [...messages.flatMap((message) => message.content), ...streaming]
    const call = blocks.find((block): block is ToolUseBlock => block.type === 'tool_use' && block.id === focusToolId)
    return call && isFileTool(call.name) ? toolFilePath(call.input) : ''
  }, [focusPath, focusToolId, messages, streaming])
  useEffect(() => {
    if (asked && folder) setSelected(pathOnDisk(folder, asked))
  }, [asked, folder, focusSeq])

  const decorationOf = (path: string, isDirectory: boolean): Decoration | undefined => {
    const at = folder ? pathInFolder(folder, path) : null
    if (at === null) return undefined
    if (isDirectory) {
      const tone = marked.folder(at)
      return tone && { tone, label: t('changes.holdsChanges') }
    }
    const change = marked.file(at)
    if (!change) return undefined
    const label = change.from ? t('changes.renamedFrom', { from: change.from }) : t(`changes.kind.${change.kind}`)
    return { tone: TONE_OF[change.kind], letter: LETTER_OF[change.kind], label }
  }

  const relative = selected && folder ? pathInFolder(folder, selected) : null
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
      <div className="flex shrink-0 items-center gap-2 border-b border-app-border-subtle px-2.5 py-1.5">
        <button type="button" className={ICON_BUTTON} aria-pressed={treeShown} aria-label={t(treeShown ? 'panel.hideTree' : 'panel.showTree')} title={t(treeShown ? 'panel.hideTree' : 'panel.showTree')} onClick={() => showTree(!treeShown)}>
          {treeShown ? <MenuFold size={13} /> : <MenuUnfold size={13} />}
        </button>
        <h2 className="min-w-0 truncate text-[13px] font-bold text-app-text">{t('panel.title')}</h2>
        {folder && <GitState changes={changes} error={error} projectId={projectId} onFollowed={refresh} onAsk={(request) => useSessionStore.getState().updateSession(sessionId, { draftPrompt: request, draftOnly: true })} />}
        <span className="flex-1" />
        <div ref={setToolbar} className="flex shrink-0 items-center gap-1 empty:hidden" />
        <button type="button" className={ICON_BUTTON} aria-label={t('fileTree.readTheFilesAgain')} title={t('fileTree.refresh')} onClick={refresh}>
          <Refresh size={13} />
        </button>
        <button type="button" className={ICON_BUTTON} onClick={onToggleMaximize} aria-label={t(isMaximized ? 'panel.restore' : 'panel.maximize')}>
          <WindowMaximizeIcon />
        </button>
        <button type="button" className={ICON_BUTTON} onClick={onClose} aria-label={t('panel.close')}>
          <WindowCloseIcon />
        </button>
      </div>

      <div className="flex min-h-0 flex-1">
        {treeShown && source && (
          <TreeColumn width={treeWidth} onWidth={setTreeWidth} resizeLabel={t('panel.resizeTree')}>
            <FileTreeView key={folder} source={source} compact selectedPath={selected} onOpenFile={setSelected} refreshKey={treeRead} decorationOf={decorationOf} reveal={selected} />
          </TreeColumn>
        )}
        <div className="flex min-w-0 flex-1 flex-col">
          {selected && folder ? (
            <ChangedFileView
              folder={folder}
              path={selected}
              toolbar={toolbar}
              change={relative === null ? undefined : marked.file(relative)}
              compared={compared}
              version={version}
              differences={differences}
              onDifferences={setDifferences}
              wrap={wrap}
              onWrap={setWrap}
            />
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-app-text-muted">
              <FileText size={26} />
              <p className="m-0 text-[13px] font-semibold text-app-text">{t(folder ? 'panel.chooseFile' : 'panel.noFolder')}</p>
            </div>
          )}
        </div>
      </div>
    </div>
  )
}
