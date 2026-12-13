import { useEffect, useState, type ReactNode } from 'react'
import { Message as Conversation } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { SelectField, Toggle } from '@renderer/components/settings/kit/SettingsControls'
import { parseLimit, parseList, ROLE_MODES, ROLE_PLACES, type Role, type RoleMode } from '@renderer/lib/roles'
import { Close, Delete } from '@renderer/pages/projects/icons'
import { Avatar } from './Avatar'
import { ModelField } from './ModelField'
import { field, iconButton, panel, panelHeader } from './look'

type SkillOption = { Name: string; Description: string; Source: string; UserInvocable?: boolean; IsHidden?: boolean }

const label = 'm-0 text-[12px] font-medium text-[var(--text-secondary)]'
const hint = 'm-0 text-[11.5px] leading-[16px] text-[var(--text-muted)]'

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3 border-b border-[var(--border-soft)] p-3.5">
      <h3 className="m-0 text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">{title}</h3>
      {children}
    </section>
  )
}

/** Names to switch on and off, as small pills. */
function Pills({ names, chosen, onToggle }: { names: string[]; chosen: string[]; onToggle: (name: string) => void }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {names.map((name) => {
        const on = chosen.includes(name)
        return (
          <button
            key={name}
            type="button"
            aria-pressed={on}
            title={name}
            onClick={() => onToggle(name)}
            className={`max-w-full cursor-pointer truncate rounded-full border px-2.5 py-1 text-[12px] ${on ? 'border-[var(--accent-primary)] bg-[var(--accent-primary)]/12 text-[var(--accent-text)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'}`}
          >
            {name}
          </button>
        )
      })}
    </div>
  )
}

const toggled = (list: string[], name: string) => (list.includes(name) ? list.filter((held) => held !== name) : [...list, name])

/**
 * A role opened beside the team: who it is, how it works and what it may use, saved with one button. Drawn afresh for
 * each role (keyed by it).
 */
export function RolePanel({ role, chiefs, onSave, onDelete, onClose, onRead }: { role: Role; chiefs: Role[]; onSave: (role: Role) => Promise<unknown>; onDelete: () => void; onClose: () => void; onRead: () => void }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.team.${name}`
  const [draft, setDraft] = useState<Role>(role)
  const [skills, setSkills] = useState<SkillOption[]>([])
  const [problem, setProblem] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [toolsText, setToolsText] = useState((role.tools ?? []).join(', '))
  const [deniedText, setDeniedText] = useState(role.disallowed_tools.join(', '))
  const [servers, setServers] = useState<string[]>([])
  const changed = JSON.stringify(draft) !== JSON.stringify(role)

  useEffect(() => {
    api
      .get<{ servers: { name: string }[] }>('/mcp/config')
      .then((answer) => setServers((answer.servers ?? []).map((server) => server.name)))
      .catch(() => {})
    api
      .get<{ skills: SkillOption[] }>('/skills')
      .then((answer) => setSkills((answer.skills ?? []).filter((skill) => skill.Source !== 'mcp' && skill.UserInvocable !== false && !skill.IsHidden)))
      .catch(() => {})
  }, [])

  const set = (fields: Partial<Role>) => setDraft((held) => ({ ...held, ...fields }))
  const submit = async () => {
    setBusy(true)
    setProblem(null)
    try {
      await onSave(draft)
    } catch (err) {
      // What was written stays, with why it was refused.
      setProblem(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }
  // A skill the role names that is not offered any more is still listed, so that it can be taken off.
  const offered = skills.map((skill) => skill.Name)
  const lost = draft.skills.filter((name) => !offered.includes(name))

  return (
    <aside aria-label={role.name} onKeyDown={(event) => event.key === 'Escape' && !event.defaultPrevented && onClose()} className={`${panel} w-[360px]`}>
      <div className={panelHeader}>
        <Avatar id={role.id} name={draft.name} size="lg" />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[13.5px] font-semibold text-[var(--text-primary)]">{draft.name || role.name}</div>
          <div className="truncate text-[11.5px] text-[var(--text-muted)]">{draft.title || t(key('noTitle'))}</div>
        </div>
        <button type="button" className={iconButton} onClick={onRead} title={t('pages.teams.conversation.open')} aria-label={t('pages.teams.conversation.open')}>
          <Conversation size={15} />
        </button>
        <button type="button" className={iconButton} onClick={onDelete} title={t(key('delete'))} aria-label={t(key('delete'))}>
          <Delete size={15} />
        </button>
        <button type="button" className={iconButton} onClick={onClose} title={t(key('close'))} aria-label={t(key('close'))}>
          <Close size={15} />
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto">
        <Section title={t('pages.teams.panel.who')}>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex min-w-0 flex-col gap-1">
              <span className={label}>{t(key('name'))}</span>
              <input className={field} value={draft.name} onChange={(event) => set({ name: event.target.value })} />
            </label>
            <label className="flex min-w-0 flex-col gap-1">
              <span className={label}>{t(key('title'))}</span>
              <input className={field} value={draft.title} onChange={(event) => set({ title: event.target.value })} />
            </label>
          </div>
          <label className="flex flex-col gap-1">
            <span className={label}>{t(key('identity'))}</span>
            <textarea className={`${field} min-h-[108px] resize-y leading-[19px]`} value={draft.identity} onChange={(event) => set({ identity: event.target.value })} />
          </label>
        </Section>

        <Section title={t('pages.teams.panel.work')}>
          <div className="flex flex-col gap-1">
            <span className={label}>{t(key('model'))}</span>
            <ModelField value={draft.model} onChange={(model) => set({ model })} />
          </div>
          <div className="flex flex-col gap-1">
            <span className={label}>{t(key('reportsTo'))}</span>
            <SelectField
              compact
              value={draft.reports_to ?? ''}
              onChange={(value) => set({ reports_to: value || null })}
              options={[{ value: '', label: t(key('reportsToNone')) }, ...chiefs.map((chief) => ({ value: chief.id, label: chief.title ? `${chief.name}, ${chief.title}` : chief.name }))]}
            />
          </div>
          <div className="flex flex-col gap-1">
            <span className={label}>{t(key('modeLabel'))}</span>
            <SelectField compact value={draft.mode} onChange={(value) => set({ mode: value as RoleMode })} options={ROLE_MODES.map((mode) => ({ value: mode, label: t(key(`mode.${mode}`)) }))} />
          </div>
          <div className="flex flex-col gap-1">
            <span className={label}>{t(key('placeLabel'))}</span>
            <SelectField
              compact
              value={typeof draft.place === 'string' ? draft.place : 'confined'}
              onChange={(place) => set({ place })}
              options={ROLE_PLACES.map((place) => ({ value: place, label: t(key(`place.${place}`)) }))}
            />
          </div>
        </Section>

        <Section title={t('pages.teams.panel.access')}>
          <div className="flex flex-col gap-1.5">
            <span className={label}>{t(key('skills'))}</span>
            {offered.length + lost.length === 0 ? <p className={hint}>{t(key('noSkills'))}</p> : <Pills names={[...offered, ...lost]} chosen={draft.skills} onToggle={(name) => set({ skills: toggled(draft.skills, name) })} />}
            <p className={hint}>{t(key('skillsHint'))}</p>
          </div>
          <div className="flex flex-col gap-1.5">
            <span className={label}>{t(key('mcpServers'))}</span>
            {servers.length === 0 ? <p className={hint}>{t(key('noMcp'))}</p> : <Pills names={servers} chosen={draft.mcp_servers} onToggle={(name) => set({ mcp_servers: toggled(draft.mcp_servers, name) })} />}
            <p className={hint}>{t(key('mcpHint'))}</p>
          </div>
          <label className="flex flex-col gap-1">
            <span className={label}>{t(key('tools'))}</span>
            <input
              className={field}
              value={toolsText}
              onChange={(event) => {
                setToolsText(event.target.value)
                const names = parseList(event.target.value)
                set({ tools: names.length > 0 ? names : null })
              }}
            />
            <span className={hint}>{t(key('toolsHint'))}</span>
          </label>
          <label className="flex flex-col gap-1">
            <span className={label}>{t(key('disallowedTools'))}</span>
            <input
              className={field}
              value={deniedText}
              onChange={(event) => {
                setDeniedText(event.target.value)
                set({ disallowed_tools: parseList(event.target.value) })
              }}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className={label}>{t(key('maxTurns'))}</span>
            <input className={field} type="number" min={1} value={draft.max_turns ?? ''} onChange={(event) => set({ max_turns: parseLimit(event.target.value) })} />
            <span className={hint}>{t(key('maxTurnsHint'))}</span>
          </label>
        </Section>

        <div className="flex items-center justify-between gap-3 p-3.5">
          <span className="text-[13px] text-[var(--text-primary)]">{t(key('enabled'))}</span>
          <Toggle label={t(key('enabled'))} enabled={draft.enabled} onChange={(enabled) => set({ enabled })} />
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-2 border-t border-[var(--border-soft)] p-2.5">
        <p className="m-0 min-w-0 flex-1 text-[12px] text-[var(--accent-danger)]">{problem}</p>
        <button
          type="button"
          disabled={!changed || busy}
          onClick={() => void submit()}
          className="h-8 shrink-0 cursor-pointer rounded-lg border-0 bg-[var(--accent-primary)] px-4 text-[13px] font-semibold text-app-on-primary hover:opacity-90 disabled:cursor-default disabled:opacity-40"
        >
          {t(key('save'))}
        </button>
      </div>
    </aside>
  )
}
