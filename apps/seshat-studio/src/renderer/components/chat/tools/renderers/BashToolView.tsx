import type { ReactNode } from 'react'
import { Terminal } from '@icon-park/react'
import { Code } from '@renderer/components/ui/Code'
import { CopyButton } from '@renderer/components/ui/CopyButton'
import { revealHidden } from '@renderer/lib/revealHidden'
import { useTranslation } from 'react-i18next'
import { fmtDuration, parseBashResult } from '../helpers'
import { shellCommand, shellLanguage } from '../shellTools'
import type { ToolViewProps } from '../types'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

const MONO = "font-['JetBrains_Mono','Fira_Code',monospace] text-[11.5px] font-normal leading-[1.55]"
const SCROLL = 'overflow-auto [scrollbar-width:thin] [scrollbar-color:var(--border-soft)_transparent]'
const COPY = 'inline-flex size-5 shrink-0 cursor-pointer items-center justify-center rounded border-0 bg-transparent p-0 text-app-text-muted opacity-0 transition-[opacity,color,background] duration-[120ms] group-hover:opacity-100 focus-visible:opacity-100 hover:bg-[var(--surface-hover)] hover:text-app-text'

type Tone = 'good' | 'bad' | 'warning' | 'quiet'

const TONES: Record<Tone, string> = {
  good: 'bg-[color-mix(in_srgb,var(--accent-success)_14%,transparent)] text-app-success',
  bad: 'bg-[color-mix(in_srgb,var(--accent-danger)_14%,transparent)] text-[var(--accent-danger)]',
  warning: 'bg-[color-mix(in_srgb,var(--accent-warning)_14%,transparent)] text-[var(--accent-warning)]',
  quiet: 'bg-[var(--surface-hover)] text-app-text-muted',
}

function Pill({ tone, children }: { tone: Tone; children: ReactNode }) {
  return <span className={cx('inline-flex shrink-0 items-center rounded-full px-1.5 py-px text-[10px] font-medium', TONES[tone])}>{children}</span>
}

/** A part of what the command answered: its name, its text, a button to copy it. */
function Answer({ label, content, error = false }: { label: string; content: string; error?: boolean }) {
  const { t } = useTranslation('chat')
  return (
    <div className={cx('group flex flex-col gap-1 border-t border-app-border-subtle px-3 py-2', error && 'bg-[color-mix(in_srgb,var(--accent-danger)_6%,transparent)]')}>
      <div className="flex h-5 items-center justify-between gap-2">
        <span className={cx('text-[9px] font-semibold uppercase tracking-[0.06em]', error ? 'text-[var(--accent-danger)]' : 'text-app-text-muted')}>{label}</span>
        <CopyButton text={content} label={t('chat.tools.renderers.bashToolView.copy')} className={COPY} />
      </div>
      <pre className={cx('m-0 max-h-[260px] whitespace-pre-wrap break-words', MONO, SCROLL, error ? 'text-[color-mix(in_srgb,var(--accent-danger)_70%,var(--text-primary))]' : 'text-app-text-secondary')}>
        {content}
      </pre>
    </div>
  )
}

/**
 * A command and what it answered, laid out as a terminal: the shell and how it ended on top, the command in code
 * colours behind its prompt, then its output, its errors and what the sandbox refused it.
 */
export function BashToolView({ tool, result, status }: ToolViewProps) {
  const { t } = useTranslation('chat')
  const command = shellCommand(tool.input)
  const language = shellLanguage(tool)
  const parsed = parseBashResult(result)
  const running = !result && (status === 'running' || status === 'pending')
  const outside = tool.name === 'run_outside_sandbox'
  // An answer this view cannot take apart (a refusal, a job started in the background) is shown as it came.
  const whole = result?.content && (!parsed || (parsed.stdout == null && parsed.stderr == null)) ? result.content : ''
  const silent = parsed != null && parsed.stdout === '' && !parsed.stderr
  // Many programs report their progress on the error output: it is an error only when the command did not succeed.
  const failed = result?.isError || (parsed?.exitCode != null && parsed.exitCode !== 0)

  return (
    <div className="flex flex-col overflow-hidden rounded-lg border border-app-border-subtle bg-[var(--code-bg)]">
      <div className="flex min-h-8 items-center gap-2 border-b border-app-border-subtle bg-[color-mix(in_srgb,var(--surface-muted)_55%,var(--code-bg))] px-3 py-1">
        <span className="inline-flex shrink-0 items-center text-app-text-muted"><Terminal size={12} /></span>
        <span className="text-[11px] font-medium text-app-text-secondary">{language === 'powershell' ? 'PowerShell' : 'Bash'}</span>
        {outside && <Pill tone="warning">{t('chat.tools.renderers.bashToolView.outsideSandbox')}</Pill>}
        <span className="ml-auto" />
        {running && <Pill tone="quiet">{t('chat.tools.renderers.bashToolView.running')}</Pill>}
        {parsed?.ended === 'timeout' && <Pill tone="warning">{t('chat.tools.renderers.bashToolView.timedOut')}</Pill>}
        {parsed?.ended === 'signal' && <Pill tone="bad">{t('chat.tools.renderers.bashToolView.signal')}</Pill>}
        {parsed?.exitCode != null && (
          <Pill tone={parsed.exitCode === 0 ? 'good' : 'bad'}>{t('chat.tools.renderers.bashToolView.exit', { code: parsed.exitCode })}</Pill>
        )}
        {result?.durationMs != null && <span className="shrink-0 text-[10px] tabular-nums text-app-text-muted">{fmtDuration(result.durationMs)}</span>}
      </div>

      {command && (
        <div className="group flex items-start gap-2 px-3 py-2.5">
          <span className={cx('shrink-0 select-none text-app-text-muted', MONO)} aria-hidden="true">{language === 'powershell' ? 'PS>' : '$'}</span>
          <div className={cx('max-h-[180px] min-w-0 flex-1', MONO, SCROLL)}>
            <Code code={revealHidden(command)} language={language} />
          </div>
          <CopyButton text={command} label={t('chat.tools.renderers.bashToolView.copy')} className={COPY} />
        </div>
      )}

      {parsed?.stdout ? <Answer label={t('chat.tools.renderers.bashToolView.output')} content={parsed.stdout} /> : null}
      {parsed?.stderr ? <Answer label={t(failed ? 'chat.tools.renderers.bashToolView.error' : 'chat.tools.renderers.bashToolView.errorOutput')} content={parsed.stderr} error={failed} /> : null}
      {silent && <div className="border-t border-app-border-subtle px-3 py-1.5 text-[11px] italic text-app-text-muted">{t('chat.tools.renderers.bashToolView.noOutput')}</div>}
      {whole && <Answer label={t(result?.isError ? 'chat.tools.renderers.bashToolView.error' : 'chat.tools.renderers.bashToolView.output')} content={whole} error={result?.isError} />}

      {parsed?.refused?.map((reason) => (
        <div key={reason} className="border-t border-app-border-subtle bg-[color-mix(in_srgb,var(--accent-warning)_8%,transparent)] px-3 py-1.5 text-[11px] text-app-text-secondary">
          <span className="font-medium text-[var(--accent-warning)]">{t('chat.tools.renderers.bashToolView.refused')}</span> {reason}
        </div>
      ))}
    </div>
  )
}
