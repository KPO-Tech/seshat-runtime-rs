// The repository's files at a branch (22.3b): the tree on the left, the file on the right, as a project's Files.
import { useMemo, useState } from 'react'
import { FileText, MenuFold, MenuUnfold } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { FileContentView } from '@renderer/components/files/FileContentView'
import { FileTreeView } from '@renderer/components/files/FileTreeView'
import { NotShown } from '@renderer/components/files/fileSource'
import { TreeColumn } from '@renderer/components/files/TreeColumn'
import { readGitHub, type FileAnswer, type LinesAnswer } from './githubRead'
import type { Branches } from './panelView'
import { BranchPicker } from './BranchPicker'
import { githubFileSource } from './githubFileSource'
import { usePanelPrefs } from './panelPrefs'
import { useGitHubRead } from './useGitHubRead'

/** The file read, and the folders open in the tree. */
export type SourcePlace = { branch: string | null; file: string | null; open: string[] }
export const firstSource: SourcePlace = { branch: null, file: null, open: [] }

type Props = {
  project: string
  /** `owner/repository`. */
  repositoryName: string
  branches: Branches
  /** The branch read. */
  at: string
  place: SourcePlace
  onPlace: (place: SourcePlace) => void
}

export function SourceView({ project, repositoryName, branches, at, place, onPlace }: Props) {
  const { t } = useTranslation('github')
  const shown = usePanelPrefs((state) => state.treeShown)
  const showTree = usePanelPrefs((state) => state.showTree)
  const treeWidth = usePanelPrefs((state) => state.treeWidth)
  const setTreeWidth = usePanelPrefs((state) => state.setTreeWidth)
  const [partial, setPartial] = useState(false)
  const name = repositoryName.slice(repositoryName.lastIndexOf('/') + 1)
  // One source for a branch: a new one reads the tree again.
  const source = useMemo(() => githubFileSource(project, at, name, setPartial), [project, at, name])

  const readText = async (path: string) => {
    const file = await readGitHub<FileAnswer>(project, { what: 'file', path, at }).catch((error: unknown) => {
      throw new NotShown(error instanceof Error ? error.message : String(error))
    })
    if (file.too_big) throw new NotShown(t('source.tooBig'))
    if (file.binary || file.text === undefined) throw new NotShown(t('source.binary'))
    return file.text
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border-soft)] px-3 py-2">
        <button
          type="button"
          className="flex size-7 cursor-pointer items-center justify-center rounded-[7px] border border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
          aria-pressed={shown}
          aria-label={t(shown ? 'source.hideTree' : 'source.showTree')}
          title={t(shown ? 'source.hideTree' : 'source.showTree')}
          onClick={() => showTree(!shown)}
        >
          {shown ? <MenuFold size={14} /> : <MenuUnfold size={14} />}
        </button>
        <BranchPicker label={t('source.branch')} value={at} branches={branches} onChoose={(branch) => onPlace({ ...place, branch, file: null })} />
        <span className="flex-1" />
        <LinesCount project={project} at={at} />
      </div>
      <div className="flex min-h-0 flex-1">
        {shown && (
          <TreeColumn width={treeWidth} onWidth={setTreeWidth} resizeLabel={t('source.resizeTree')}>
            <FileTreeView
              key={at}
              source={source}
              title={t('source.files')}
              selectedPath={place.file}
              onOpenFile={(file) => onPlace({ ...place, file })}
              initialOpen={place.open}
              onOpenChange={(open) => onPlace({ ...place, open })}
              searchNote={partial ? t('source.searchPartial') : undefined}
            />
          </TreeColumn>
        )}
        <div className="flex min-w-0 flex-1 flex-col">
          {place.file ? (
            <FileContentView key={`${at} ${place.file}`} path={place.file} relativePath={place.file} readText={readText} copyPath untrusted />
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-[var(--text-muted)]">
              <FileText size={26} />
              <p className="m-0 text-[13px] font-semibold text-[var(--text-primary)]">{t('source.chooseFile')}</p>
            </div>
          )}
        </div>
      </div>
    </div>
  )
}

/** The lines of code of the branch shown, with their languages on hover. */
function LinesCount({ project, at }: { project: string; at: string }) {
  const { t, i18n } = useTranslation('github')
  const read = useGitHubRead<LinesAnswer>(project, { what: 'lines', at })
  const number = (value: number) => new Intl.NumberFormat(i18n.language).format(value)
  const box = 'flex h-7 shrink-0 items-center gap-1.5 rounded-[7px] border border-[var(--border-soft)] px-2.5 text-[12px] text-[var(--text-secondary)]'
  const count = read.data
  if (!count) {
    return read.error
      ? <button type="button" className={`${box} cursor-pointer bg-transparent`} title={read.error} onClick={read.reload}>{t('lines.unread')}</button>
      : <span className={box} role="status">{t('lines.counting')}</span>
  }
  if (count.too_big || count.lines === undefined) return <span className={box}>{t('lines.tooBig')}</span>
  const detail = [
    t('lines.detail', { files: number(count.files ?? 0) }),
    ...(count.languages ?? []).map((language) => `${language.name}: ${number(language.lines)}`),
  ].join('\n')
  return (
    <span className={box} title={detail}>
      {count.partial && <span>{t('lines.atLeast')}</span>}
      <strong className="font-mono font-semibold text-[var(--text-primary)]">{number(count.lines)}</strong>
      <span>{t('lines.unit', { count: count.lines })}</span>
    </span>
  )
}
