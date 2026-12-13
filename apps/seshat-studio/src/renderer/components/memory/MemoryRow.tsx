import { useState } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import { api } from '@renderer/api/client'
import { currentLanguage } from '@renderer/i18n'
import { ActionButton, Chip } from '@renderer/components/settings/kit'
import { diffWords } from '@renderer/lib/wordDiff'
import { useDialogsStore } from '@renderer/stores/dialogs'
import type { HostMemory } from '@renderer/stores/memoryRequests'
import { DiffText } from './MemoryCompare'

// One memory on the Memories page (14.18e2): what it says, where it came from (the conversation opens from it), and
// what the person can do with it: edit it (a new version, in their own words), read its history, set it aside, delete
// it.

/** A memory as the page lists it, with the conversation it came from. */
export type ListedMemory = HostMemory & { session?: string | null }

type Props = {
  memory: ListedMemory
  /** The name of the project it belongs to, when it is a project's (14.18g2). */
  projectName?: string
  /** Something changed: the page reads its list again. */
  onChanged: () => void
  onError: (message: string) => void
}

const inputClass =
  'h-9 w-full rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]'

export function MemoryRow({ memory, projectName, onChanged, onError }: Props) {
  const { t } = useTranslation('settings')
  const navigate = useNavigate()
  const [editing, setEditing] = useState<string | null>(null)
  const [history, setHistory] = useState<ListedMemory[] | null>(null)
  const [busy, setBusy] = useState(false)
  const active = (memory.status ?? 'active') === 'active'

  async function act(work: () => Promise<unknown>, failure: string) {
    if (busy) return
    setBusy(true)
    try {
      await work()
      onChanged()
    } catch (err) {
      onError(err instanceof Error ? err.message : failure)
    } finally {
      setBusy(false)
    }
  }

  async function toggleHistory() {
    if (history) {
      setHistory(null)
      return
    }
    try {
      const found = await api.get<{ memories: ListedMemory[] }>(`/memories/${encodeURIComponent(memory.id)}/history`)
      setHistory(found.memories)
    } catch (err) {
      onError(err instanceof Error ? err.message : t('memories.errors.load'))
    }
  }

  function openConversation(session: string) {
    useDialogsStore.getState().close()
    navigate(`/conversation/${encodeURIComponent(session)}`)
  }

  return (
    <div className="grid gap-2 border-b border-[var(--border-soft)] px-4 py-3 last:border-b-0">
      <div className="flex items-start gap-3">
        <div className="min-w-0 flex-1">
          {editing === null ? (
            <div className="whitespace-pre-wrap break-words text-[13px] font-medium text-[var(--text-primary)]">{memory.value}</div>
          ) : (
            <input
              value={editing}
              aria-label={t('memories.manage.editAria')}
              autoFocus
              onChange={(event) => setEditing(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Escape') setEditing(null)
                if (event.key === 'Enter' && editing.trim()) void act(() => api.put(`/memories/${encodeURIComponent(memory.id)}`, { value: editing }), t('memories.errors.save'))
              }}
              className={inputClass}
            />
          )}
          <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11.5px] text-[var(--text-muted)]">
            <span>{memoryOrigin(memory, t)}</span>
            <span>·</span>
            <span>{formatMemoryDate(memory.created_at)}</span>
            {memory.session && (
              <>
                <span>·</span>
                <button
                  type="button"
                  onClick={() => openConversation(memory.session as string)}
                  className="cursor-pointer border-0 bg-transparent p-0 text-[11.5px] text-[var(--accent-text)] underline-offset-2 hover:underline"
                >
                  {t('memories.manage.openConversation')}
                </button>
              </>
            )}
          </div>
        </div>
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">
          {projectName && <Chip>{t('memories.scopes.inProject', { name: projectName })}</Chip>}
          {!active && memory.status && <Chip>{t(`memories.status.${memory.status}`)}</Chip>}
          <Chip>{memoryTypeLabel(memory.type, t)}</Chip>
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-end gap-1.5">
        {editing !== null ? (
          <>
            <ActionButton type="button" onClick={() => setEditing(null)} disabled={busy}>
              {t('memories.manage.cancel')}
            </ActionButton>
            <ActionButton
              type="button"
              tone="primary"
              disabled={busy || !editing.trim() || editing.trim() === memory.value}
              onClick={() => void act(() => api.put(`/memories/${encodeURIComponent(memory.id)}`, { value: editing }), t('memories.errors.save'))}
            >
              {t('memories.manage.save')}
            </ActionButton>
          </>
        ) : (
          <>
            {active && (
              <ActionButton type="button" onClick={() => setEditing(memory.value)} disabled={busy}>
                {t('memories.manage.edit')}
              </ActionButton>
            )}
            <ActionButton type="button" onClick={() => void toggleHistory()} aria-expanded={history !== null}>
              {history ? t('memories.manage.hideHistory') : t('memories.manage.history')}
            </ActionButton>
            {active && (
              <ActionButton type="button" disabled={busy} onClick={() => void act(() => api.post(`/memories/${encodeURIComponent(memory.id)}/retire`), t('memories.errors.save'))}>
                {t('memories.manage.setAside')}
              </ActionButton>
            )}
            <ActionButton type="button" tone="danger" disabled={busy} onClick={() => void act(() => api.delete(`/memories/${encodeURIComponent(memory.id)}`), t('memories.errors.delete'))}>
              {t('memories.delete')}
            </ActionButton>
          </>
        )}
      </div>

      {history && <MemoryHistory versions={history} />}
    </div>
  )
}

/** The versions of a memory, oldest first, each with the words it changed from the one before. */
function MemoryHistory({ versions }: { versions: ListedMemory[] }) {
  const { t } = useTranslation('settings')
  return (
    <ol className="m-0 grid list-none gap-2 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] p-3">
      {versions.map((version, index) => {
        const before = versions[index - 1]
        const parts = before ? diffWords(before.value, version.value).after : [{ text: version.value, changed: false }]
        return (
          <li key={version.id} className="grid gap-0.5">
            <div className="text-[10.5px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
              {t('memories.manage.version', { number: index + 1 })} · {formatMemoryDate(version.created_at)} · {memoryOrigin(version, t)}
              {version.status && version.status !== 'active' ? ` · ${t(`memories.status.${version.status}`)}` : ''}
            </div>
            <div className="whitespace-pre-wrap break-words text-[13px] text-[var(--text-primary)]">
              <DiffText parts={parts} tone="new" />
            </div>
          </li>
        )
      })}
    </ol>
  )
}

// The types are what the server stores; only their names are translated, and one the server adds later is shown as it came.
const MEMORY_TYPE_KEYS: Record<string, string> = {
  all: 'settings:memories.types.all',
  preference: 'settings:memories.types.preference',
  instruction: 'settings:memories.types.instruction',
  pattern: 'settings:memories.types.pattern',
  fact: 'settings:memories.types.fact',
  context: 'settings:memories.types.context',
  procedure: 'settings:memories.types.procedure',
  pitfall: 'settings:memories.types.pitfall',
  decision: 'settings:memories.types.decision',
  project: 'settings:memories.types.project',
  person: 'settings:memories.types.person',
  tool: 'settings:memories.types.tool'
}

/** Where a memory came from: said by the person, learned from a chat, or taken from a source it names. */
export function memoryOrigin(memory: HostMemory, t: TFunction): string {
  if (memory.origin === 'source') return t('memories.origin.source', { source: memory.origin_source || '?' })
  if (memory.origin === 'stated' || memory.origin === 'inferred') return t(`memories.origin.${memory.origin}`)
  return ''
}

export function memoryTypeLabel(type: string, t: TFunction) {
  const key = MEMORY_TYPE_KEYS[type]
  return key ? t(key) : type.charAt(0).toUpperCase() + type.slice(1)
}

function formatMemoryDate(value: number) {
  if (!value) return ''
  return new Date(value * 1000).toLocaleDateString(currentLanguage(), { year: 'numeric', month: 'short', day: 'numeric' })
}
