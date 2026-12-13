import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { SettingsPage, SettingsTabs, type SettingsTab } from '../../settings/kit'
import { DownloadedTab } from '../local/DownloadedTab'
import { EnginesSection } from '../local/EnginesSection'
import { ModelsConfig } from './ModelsConfig'

type Tab = 'overview' | 'defaults' | 'downloaded'
const TABS: Array<SettingsTab<Tab>> = [
  { id: 'overview', label: 'config:local.tabs.overview' },
  { id: 'defaults', label: 'config:local.tabs.defaults' },
  { id: 'downloaded', label: 'config:local.tabs.downloaded' }
]

/**
 * Models: this machine and the engines that run models on it (Overview), what new conversations use and what each
 * provider offers (Defaults), and what is on this machine (Downloaded).
 */
export function ModelsPage() {
  const { t } = useTranslation('config')
  const [tab, setTab] = useState<Tab>('overview')
  const tabs = <SettingsTabs tabs={TABS.map((item) => ({ ...item, label: t(item.label) }))} value={tab} onChange={setTab} />
  if (tab === 'defaults') return <ModelsConfig tabs={tabs} />
  return (
    <SettingsPage id="models" tabs={tabs}>
      {tab === 'overview' ? <EnginesSection /> : <DownloadedTab />}
    </SettingsPage>
  )
}
