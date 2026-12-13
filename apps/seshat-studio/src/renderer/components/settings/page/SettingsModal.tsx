import { useEffect, useState } from 'react'
import { Close, SettingTwo } from '@icon-park/react'
import { edition } from '@renderer/lib/edition'
import { useOverlayStore } from '@renderer/stores/overlay'
import { useMemoryRequests } from '@renderer/stores/memoryRequests'
import { useTranslation } from 'react-i18next'
import { GROUP_KEYS, findSection, groupSections, visibleSections, type SettingsSectionId } from './sections'
import { SettingsSectionView } from './SettingsSectionView'

type Props = {
  initialSection: SettingsSectionId
  onClose: () => void
}

/** Settings: one raised window with every page listed on its left, whatever used to be in Settings and in Config. */
export function SettingsModal({ initialSection, onClose }: Props) {
  const { t } = useTranslation('settings')
  const [active, setActive] = useState<SettingsSectionId>(findSection(initialSection, edition).id)
  const def = findSection(active, edition)
  const groups = groupSections(visibleSections(edition))
  // A dot on Memories while a memory waits to be confirmed (14.18d2b).
  const memoriesToConfirm = useMemoryRequests((state) => state.pending.length)
  useEffect(() => {
    void useMemoryRequests.getState().loadPending()
  }, [])

  // A window over the app freezes the browser view that sits behind it.
  useEffect(() => {
    useOverlayStore.getState().setModalOpen(true)
    return () => useOverlayStore.getState().setModalOpen(false)
  }, [])

  useEffect(() => {
    const escape = (event: KeyboardEvent) => event.key === 'Escape' && onClose()
    document.addEventListener('keydown', escape)
    return () => document.removeEventListener('keydown', escape)
  }, [onClose])

  // A window over the app, a maximized panel included (z-200); the dialogs it opens come above it (z-1500).
  return (
    <div className="fixed inset-0 z-[1400] flex items-center justify-center bg-black/55 px-8 py-8 backdrop-blur-sm" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div role="dialog" aria-modal="true" aria-label={t('modal.title')} className="relative flex h-full max-h-[820px] w-full max-w-[1280px] flex-col overflow-hidden rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-root)] shadow-[0_26px_90px_rgba(0,0,0,0.45)]">
        <header className="flex h-12 shrink-0 items-center justify-between border-b border-[var(--border-soft)] pl-4 pr-2.5">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="flex size-6 shrink-0 items-center justify-center rounded-md bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]">
              <SettingTwo theme="filled" size={14} fill="currentColor" />
            </span>
            <span className="text-[14px] font-semibold text-[var(--text-primary)]">{t('modal.title')}</span>
          </div>
          <button type="button" onClick={onClose} aria-label={t('modal.close')} className="flex size-8 cursor-pointer items-center justify-center rounded-lg border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]">
            <Close theme="outline" size={16} />
          </button>
        </header>

        <div className="flex min-h-0 flex-1">
          <aside className="no-scrollbar flex w-[236px] shrink-0 flex-col overflow-y-auto border-r border-[var(--border-soft)] bg-[var(--surface-sidebar)] px-2.5 pb-3 pt-3.5">
            <nav className="grid gap-3.5" aria-label={t('modal.pages')}>
              {groups.map(([group, items]) => (
                <div key={group}>
                  <div className="mb-1 px-2.5 text-[10px] font-bold uppercase tracking-wide text-[var(--text-muted)]">{t(GROUP_KEYS[group])}</div>
                  <div className="grid gap-px">
                    {items.map((section) => {
                      const SectionIcon = section.icon
                      const selected = section.id === active
                      return (
                        <button
                          key={section.id}
                          type="button"
                          aria-current={selected ? 'page' : undefined}
                          onClick={() => setActive(section.id)}
                          className={`flex h-8 cursor-pointer items-center gap-2.5 rounded-lg border-0 px-2.5 text-left text-[13px] font-medium ${selected ? 'bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'}`}
                        >
                          <SectionIcon theme="outline" size={16} />
                          <span className="truncate">{t(section.labelKey)}</span>
                          {section.id === 'memories' && memoriesToConfirm > 0 && (
                            <span
                              className="ml-auto size-2 shrink-0 rounded-full bg-[var(--accent-danger)]"
                              aria-label={t('memories.confirm.pendingCard', { count: memoriesToConfirm })}
                            />
                          )}
                        </button>
                      )
                    })}
                  </div>
                </div>
              ))}
            </nav>
          </aside>

          <section className="no-scrollbar @container min-w-0 flex-1 overflow-y-auto px-8 pb-10 pt-6">
            <div className="mx-auto w-full max-w-[1000px]">
              <SettingsSectionView id={def.id} />
            </div>
          </section>
        </div>
      </div>
    </div>
  )
}
