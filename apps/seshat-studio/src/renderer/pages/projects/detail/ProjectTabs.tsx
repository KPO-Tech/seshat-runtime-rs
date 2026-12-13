import { TabBar, type TabItem } from '@renderer/components/ui/TabBar'
import { Board, FileText, Folder, Notes, Team, Time } from '../icons'
import { useTranslation } from 'react-i18next'

export type Tab = 'overview' | 'files' | 'sessions' | 'notes' | 'board' | 'team'

/** The tabs of a project page: Overview, Files, Sessions (with how many), Notes (off for now) and Board. */
export function ProjectTabs({ tab, sessionCount, hasBoard, onSelect }: { tab: Tab; sessionCount: number; hasBoard: boolean; onSelect: (tab: Tab) => void }) {
  const { t } = useTranslation('shell')
  const tabs: TabItem<Tab>[] = [
    { id: 'overview', label: t('pages.projects.detail.tabOverview'), icon: <Folder size={14} /> },
    { id: 'files', label: t('pages.projects.detail.tabFiles'), icon: <FileText size={14} /> },
    { id: 'sessions', label: t('pages.projects.detail.tabSessions'), icon: <Time size={14} />, count: sessionCount },
    // Greyed until the notes are thought over again: the page is kept, its tab cannot be opened.
    { id: 'notes', label: t('pages.projects.detail.tabNotes'), icon: <Notes size={14} />, disabled: true, title: t('pages.projects.detail.index.comingBackSoon') },
    // The kanban of the project's parts (26.2), kept by the host: a project it has not registered has none yet.
    { id: 'board', label: t('pages.projects.detail.tabBoard'), icon: <Board size={14} />, disabled: !hasBoard, title: t('pages.projects.detail.board.notRegistered') },
    // The roles of the project's team (29.1), kept by the host like the board.
    { id: 'team', label: t('pages.projects.detail.tabTeam'), icon: <Team size={14} />, disabled: !hasBoard, title: t('pages.projects.detail.board.notRegistered') }
  ]
  return <TabBar tabs={tabs} value={tab} onChange={onSelect} ariaLabel={t('pages.projects.detail.index.project')} className="mt-3" />
}
