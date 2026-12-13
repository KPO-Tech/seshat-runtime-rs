import { AgentConfig } from '@renderer/components/config/agent/AgentConfig'
import { BrowserConfig } from '@renderer/components/config/browser/BrowserConfig'
import { CloudConfig } from '@renderer/components/config/cloud/CloudConfig'
import { DocumentsConfig } from '@renderer/components/config/documents/DocumentsConfig'
import { EnvironmentConfig } from '@renderer/components/config/environment/EnvironmentConfig'
import { MCPConfig } from '@renderer/components/config/mcp/MCPConfig'
import { ModelsPage } from '@renderer/components/config/models/ModelsPage'
import { AudioConfig } from '@renderer/components/config/multimodal/AudioConfig'
import { ImageConfig } from '@renderer/components/config/multimodal/ImageConfig'
import { ProvidersConfig } from '@renderer/components/config/providers/ProvidersConfig'
import { SearchConfig } from '@renderer/components/config/search/SearchConfig'
import { SkillsConfig } from '@renderer/components/config/skills/SkillsConfig'
import { StorageConfig } from '@renderer/components/config/storage/StorageConfig'
import { TitlesConfig } from '@renderer/components/config/titles/TitlesConfig'
import { WebSearchConfig } from '@renderer/components/config/web-search/WebSearchConfig'
import { useAuth } from '@renderer/hooks/useAuth'
import { AboutSettings } from '../AboutSettings'
import { AccountSettings } from '../AccountSettings'
import { AppearanceSettings } from '../AppearanceSettings'
import { DataControlsSettings } from '../DataControlsSettings'
import { LanguageNotificationsSettings } from '../LanguageNotificationsSettings'
import { MemoriesSettings } from '../MemoriesSettings'
import { ShortcutsSettings } from '../ShortcutsSettings'
import type { SettingsSectionId } from './sections'

/** The content of one page of Settings: every page draws its own header with the kit. */
export function SettingsSectionView({ id }: { id: SettingsSectionId }) {
  return <SectionContent id={id} />
}

function SectionContent({ id }: { id: SettingsSectionId }) {
  const { user, logout } = useAuth()

  switch (id) {
    case 'language-notifications':
      return <LanguageNotificationsSettings />
    case 'appearance':
      return <AppearanceSettings />
    case 'shortcuts':
      return <ShortcutsSettings />
    case 'account':
      return user ? <AccountSettings user={user} displayName={user.display_name || user.email} onLogout={() => void logout()} /> : null
    case 'providers':
      return <ProvidersConfig />
    case 'models':
      return <ModelsPage />
    case 'titles':
      return <TitlesConfig />
    case 'agent':
      return <AgentConfig />
    case 'web-search':
      return <WebSearchConfig />
    case 'browser':
      return <BrowserConfig />
    case 'documents':
      return <DocumentsConfig />
    case 'search':
      return <SearchConfig />
    case 'image':
      return <ImageConfig />
    case 'audio':
      return <AudioConfig />
    case 'mcp':
      return <MCPConfig />
    case 'environment':
      return <EnvironmentConfig />
    case 'storage':
      return <StorageConfig />
    case 'skills':
      return <SkillsConfig />
    case 'memories':
      return <MemoriesSettings />
    case 'data-controls':
      return <DataControlsSettings />
    case 'about':
      return <AboutSettings />
    case 'cloud':
      return <CloudConfig />
  }
}
