import type { ReactNode } from 'react'
import { Close } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import type { WorkflowStep } from '@renderer/components/chat/workflow/runTypes'
import { StepIcon } from './workflowIcons'
import { ACCESS, ENDS, GIVEN, known } from './workflowGraph'

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-1.5">
      <h3 className="m-0 text-[12px] font-medium uppercase tracking-wide text-[var(--text-faint)]">{title}</h3>
      {children}
    </section>
  )
}

/** A text the host sends, shown as it is: what a model is told is read exactly. */
function Text({ children }: { children: string }) {
  return (
    <pre className="m-0 max-h-[320px] overflow-auto whitespace-pre-wrap rounded-lg border border-[var(--border-soft)] bg-[var(--surface-muted)] p-3 font-mono text-[12px] leading-relaxed text-[var(--text-primary)]">
      {children}
    </pre>
  )
}

/** What one step runs as: who runs it, what it is told, which tools it has, what it is given and what ends it. */
export function StepDetail({ step, index, onClose }: { step: WorkflowStep; index: number; onClose: () => void }) {
  const { t } = useTranslation('workflows')
  const given = [...step.given].sort((a, b) => GIVEN.indexOf(a as (typeof GIVEN)[number]) - GIVEN.indexOf(b as (typeof GIVEN)[number]))
  return (
    <aside aria-label={t('detail.title')} className="flex h-full w-[380px] shrink-0 flex-col gap-4 overflow-y-auto border-l border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <header className="flex items-start gap-2">
        <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--surface-muted)] text-[var(--text-secondary)]">
          <StepIcon kind={step.kind} size={18} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="text-[11px] text-[var(--text-faint)]">{t('detail.stepNumber', { number: index + 1 })}</div>
          <h2 className="m-0 text-[16px] font-semibold text-[var(--text-primary)]">{t(`steps.${step.kind}.name`, { defaultValue: step.kind })}</h2>
        </div>
        <button type="button" onClick={onClose} aria-label={t('detail.close')} className="cursor-pointer rounded-md p-1 text-[var(--text-muted)] hover:bg-[var(--surface-hover)]">
          <Close theme="outline" size={14} />
        </button>
      </header>

      <p className="m-0 text-[13px] leading-snug text-[var(--text-secondary)]">{t(`steps.${step.kind}.about`, { defaultValue: '' })}</p>

      <Section title={t('detail.runsAs')}>
        <p className="m-0 text-[13px] text-[var(--text-primary)]">
          {step.access === 'host' ? t('detail.noModel') : step.preset ? t('detail.preset', { name: step.preset }) : t('detail.ownAgent')}
        </p>
        <p className="m-0 text-[12px] text-[var(--text-secondary)]">{step.writes ? t('step.writesLong') : t('step.readsOnly')}</p>
      </Section>

      <Section title={t('detail.tools')}>
        <p className="m-0 text-[13px] text-[var(--text-primary)]">
          {known(ACCESS, step.access) ? t(`access.${step.access}.long`) : step.access}
        </p>
        {step.tools.length > 0 && (
          <p className="m-0 flex flex-wrap items-center gap-1.5 text-[12px] text-[var(--text-secondary)]">
            {t('detail.ownTools')}
            {step.tools.map((tool) => (
              <code key={tool} className="rounded bg-[var(--surface-muted)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-primary)]">
                {tool}
              </code>
            ))}
          </p>
        )}
      </Section>

      <Section title={t('detail.given')}>
        <ul className="m-0 flex list-disc flex-col gap-0.5 pl-5 text-[13px] text-[var(--text-primary)]">
          {given.map((name) => (
            <li key={name}>{known(GIVEN, name) ? t(`given.${name}`) : name}</li>
          ))}
        </ul>
      </Section>

      <Section title={t('detail.ends')}>
        <p className="m-0 text-[13px] text-[var(--text-primary)]">{known(ENDS, step.ends) ? t(`ends.${step.ends}`) : step.ends}</p>
      </Section>

      <Section title={t('detail.instruction')}>
        {step.instruction ? (
          <>
            <Text>{step.instruction}</Text>
            <p className="m-0 text-[11px] text-[var(--text-faint)]">{t('detail.placeholders')}</p>
          </>
        ) : (
          <p className="m-0 text-[13px] text-[var(--text-secondary)]">{t('detail.noInstruction')}</p>
        )}
      </Section>

      {step.prompt && (
        <Section title={t('detail.prompt', { name: step.preset ?? '' })}>
          <Text>{step.prompt}</Text>
        </Section>
      )}
    </aside>
  )
}
