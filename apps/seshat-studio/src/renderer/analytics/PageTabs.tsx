// The pages of a dashboard, at the foot of its canvas (phase 33, 33.11): one is shown at a time; in edit mode they are added,
// renamed by a double click and removed.
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Close, Plus } from '@icon-park/react'

type Props = {
  names: string[]
  page: number
  onPage: (page: number) => void
  edit?: { add: () => void; rename: (page: number, name: string) => void; remove: (page: number) => void }
  trailing?: React.ReactNode
}

export function PageTabs({ names, page, onPage, edit, trailing }: Props) {
  const { t } = useTranslation('chat')
  const [naming, setNaming] = useState(0)
  const plain = 'flex cursor-pointer items-center justify-center border-0 bg-transparent text-app-text-muted hover:text-app-text'
  return (
    <div className="flex h-9 shrink-0 items-stretch gap-1 overflow-x-auto border-t border-app-border-subtle px-2">
      <div role="tablist" aria-label={t('chat.analytics.formatPage')} className="flex items-stretch">
        {names.map((name, index) => {
          const n = index + 1
          const label = name || t('chat.analytics.pageNumber', { n })
          return (
            <div key={n} className={`flex items-center border-t-2 ${page === n ? 'border-[var(--accent-primary)]' : 'border-transparent'}`}>
              {naming === n ? (
                <input
                  autoFocus
                  defaultValue={name}
                  placeholder={label}
                  maxLength={60}
                  aria-label={t('chat.analytics.formatPageName')}
                  onBlur={(event) => {
                    setNaming(0)
                    edit?.rename(n, event.target.value.trim())
                  }}
                  onKeyDown={(event) => event.key === 'Enter' && event.currentTarget.blur()}
                  className="w-32 rounded-[3px] border border-app-border-subtle bg-transparent px-1 text-[12px] text-app-text outline-none"
                />
              ) : (
                <button type="button" role="tab" aria-selected={page === n} onClick={() => onPage(n)} onDoubleClick={() => edit && setNaming(n)} className={`${plain} h-full whitespace-nowrap px-3 text-[12px] ${page === n ? '!text-app-text' : ''}`}>
                  {label}
                </button>
              )}
              {edit && page === n && names.length > 1 && (
                <button type="button" aria-label={t('chat.analytics.pageRemove')} title={t('chat.analytics.pageRemove')} onClick={() => edit.remove(n)} className={`${plain} size-5`}>
                  <Close size={11} />
                </button>
              )}
            </div>
          )
        })}
      </div>
      {edit && (
        <button type="button" aria-label={t('chat.analytics.pageAdd')} title={t('chat.analytics.pageAdd')} onClick={edit.add} className={`${plain} px-2`}>
          <Plus size={14} />
        </button>
      )}
      <span className="ml-auto flex items-center whitespace-nowrap text-[11px] tabular-nums text-app-text-muted">{trailing}</span>
    </div>
  )
}
