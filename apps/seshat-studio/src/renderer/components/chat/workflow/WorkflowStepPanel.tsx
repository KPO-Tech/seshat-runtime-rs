import { useTranslation } from 'react-i18next'
import { openInAppBrowser } from '@renderer/lib/openInAppBrowser'
import { useWorkflowRuns, type CheckResult, type Finding, type ReviewRecord, type StepKind } from '@renderer/stores/workflowRuns'
import { openStepSession } from './openStep'

// A workflow step's detail, on the right (14.20e2): a checks step as the host ran it, a review step ending on its verdict
// card (what was judged, and apart from it what was proven by the host's checks), a plan step's note. A build opens its
// own session instead (see openStep).

const SEVERITY: Record<Finding['severity'], string> = {
  blocker: 'bg-app-error/15 text-app-error',
  major: 'bg-[var(--accent-primary)]/15 text-[var(--accent-text)]',
  minor: 'bg-[var(--surface-hover)] text-[var(--text-primary)]',
  nit: 'bg-[var(--surface-hover)] text-app-text-muted',
}

const DECISION: Record<ReviewRecord['verdict']['decision'], string> = {
  approve: 'bg-app-success/15 text-app-success',
  changes: 'bg-[var(--accent-primary)]/15 text-[var(--accent-text)]',
  block: 'bg-app-error/15 text-app-error',
}

function seconds(ms: number): string {
  return `${(ms / 1000).toFixed(1)} s`
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="mb-3">
      <h3 className="m-0 mb-1.5 text-[11px] font-bold uppercase tracking-[0.06em] text-app-text-muted">{title}</h3>
      {children}
    </section>
  )
}

/** Each check, passed or failed, with the end of a failed one's output. */
export function CheckList({ results }: { results: CheckResult[] }) {
  const { t } = useTranslation('chat')
  return (
    <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
      {results.map((result) => (
        <li key={result.name} className="rounded-md border border-[var(--border-soft)] p-2">
          <div className="flex items-center gap-2 text-[12px]">
            <span aria-hidden className={`size-2 shrink-0 rounded-full ${result.passed ? 'bg-app-success' : 'bg-app-error'}`} />
            <span className="font-medium text-[var(--text-primary)]">{result.name}</span>
            <code className="min-w-0 flex-1 truncate text-[11px] text-app-text-muted" title={result.command}>{result.command}</code>
            <span className={`shrink-0 text-[11px] ${result.passed ? 'text-app-text-muted' : 'text-app-error'}`}>
              {result.error
                ? t('chat.workflow.couldNotRun')
                : result.timed_out
                  ? t('chat.workflow.timedOut')
                  : t('chat.workflow.exitCode', { code: result.exit_code ?? '?', duration: seconds(result.duration_ms) })}
            </span>
          </div>
          {!result.passed && (result.stdout_tail || result.stderr_tail || result.error) && (
            <pre className="m-0 mt-1.5 max-h-48 overflow-auto whitespace-pre-wrap rounded bg-[var(--color-code-bg)] p-2 font-mono text-[10.5px] leading-snug text-[var(--color-code-fg)]">
              {[result.error, result.stdout_tail, result.stderr_tail].filter(Boolean).join('\n')}
            </pre>
          )}
        </li>
      ))}
    </ul>
  )
}

/** The verdict of a review: what the reviewer judged, and apart from it what the host proved. */
export function VerdictCard({ review }: { review: ReviewRecord }) {
  const { t } = useTranslation('chat')
  const { verdict } = review
  return (
    <div className="rounded-lg border border-[var(--border-soft)] p-3">
      <div className="mb-2 flex items-center gap-2">
        <span className={`rounded-full px-2 py-0.5 text-[11px] font-bold uppercase ${DECISION[verdict.decision]}`}>{t(`chat.workflow.decision.${verdict.decision}`)}</span>
        {verdict.plan_version !== undefined && <span className="text-[11px] text-app-text-muted">{t('chat.workflow.againstPlan', { version: verdict.plan_version })}</span>}
      </div>
      <p className="m-0 mb-3 text-[12.5px] leading-relaxed text-[var(--text-primary)]">{verdict.summary}</p>
      <Section title={t('chat.workflow.findings')}>
        {verdict.findings.length === 0 ? (
          <p className="m-0 text-[12px] text-app-text-muted">{t('chat.workflow.noFindings')}</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {verdict.findings.map((finding, index) => (
              <li key={index} className="flex flex-col gap-0.5 text-[12px]">
                <span className="flex items-center gap-1.5">
                  <span className={`rounded px-1.5 py-px text-[10px] font-semibold uppercase ${SEVERITY[finding.severity]}`}>{t(`chat.workflow.severity.${finding.severity}`)}</span>
                  <code className="text-[11px] text-[var(--text-primary)]">{finding.line ? `${finding.file}:${finding.line}` : finding.file}</code>
                </span>
                <span className="text-app-text-muted">{finding.message}</span>
              </li>
            ))}
          </ul>
        )}
      </Section>
      <Section title={t('chat.workflow.judged')}>
        <ul className="m-0 list-disc pl-4 text-[12px] text-app-text-muted">
          {verdict.judged.map((item) => <li key={item}>{item}</li>)}
        </ul>
      </Section>
      <Section title={t('chat.workflow.proven')}>
        {review.checks ? <CheckList results={review.checks.results} /> : <p className="m-0 text-[12px] text-app-text-muted">{t('chat.workflow.notProven')}</p>}
      </Section>
    </div>
  )
}

/** The panel's body: the step named by `stepKey` (`<run>#<index of the step record>`). */
export function WorkflowStepPanel({ sessionId, stepKey }: { sessionId: string; stepKey: string }) {
  const { t } = useTranslation('chat')
  const [runId, rawIndex] = stepKey.split('#')
  const run = useWorkflowRuns((s) => (s.runsBySession[sessionId] ?? []).find((r) => r.id === runId))
  const step = run?.steps[Number(rawIndex)]
  if (!run || !step) return <p className="m-0 p-4 text-[12px] text-app-text-muted">{t('chat.workflow.stepGone')}</p>
  const label = (kind: StepKind) => t(`chat.workflow.step.${kind}`)
  return (
    <div className="h-full overflow-y-auto p-3.5">
      <div className="mb-3 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11.5px] text-app-text-muted">
        <span className="font-semibold text-[var(--text-primary)]">{label(step.kind)}</span>
        {step.kind !== 'plan' && <span>{t('chat.workflow.round', { round: step.round })}</span>}
        <span>{t(`chat.workflow.stepState.${step.state}`)}</span>
        {step.tokens > 0 && <span>{t('chat.workflow.tokens', { count: step.tokens })}</span>}
      </div>
      {step.note && step.kind !== 'review' && <p className="m-0 mb-3 text-[12.5px] text-[var(--text-primary)]">{step.note}</p>}
      {(step.kind === 'pull_request' || step.kind === 'merge') && run.git && (
        <dl className="m-0 mb-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-[12px]">
          <dt className="text-app-text-muted">{t('chat.workflow.git.branch')}</dt>
          <dd className="m-0 font-mono text-[var(--text-primary)]">{run.git.branch}</dd>
          <dt className="text-app-text-muted">{t('chat.workflow.git.into')}</dt>
          <dd className="m-0 font-mono text-[var(--text-primary)]">{run.git.base_branch}</dd>
          {run.git.commit && (
            <>
              <dt className="text-app-text-muted">{t('chat.workflow.git.commit')}</dt>
              <dd className="m-0 font-mono text-[var(--text-primary)]">{run.git.commit.slice(0, 7)}</dd>
            </>
          )}
          {run.git.pull_request && (
            <>
              <dt className="text-app-text-muted">{t('chat.workflow.git.pullRequest')}</dt>
              <dd className="m-0">
                <button type="button" onClick={() => openInAppBrowser(run.git?.pull_request?.url ?? '')} className="cursor-pointer border-0 bg-transparent p-0 text-[12px] text-[var(--accent-text)] hover:underline">
                  #{run.git.pull_request.number}
                </button>
              </dd>
            </>
          )}
        </dl>
      )}
      {step.kind === 'checks' && (step.checks ? <CheckList results={step.checks} /> : <p className="m-0 text-[12px] text-app-text-muted">{t('chat.workflow.noChecks')}</p>)}
      {step.kind === 'review' && (
        <>
          {step.review ? <VerdictCard review={step.review} /> : <p className="m-0 mb-3 text-[12px] text-app-text-muted">{step.state === 'running' ? t('chat.workflow.reviewing') : (step.note ?? t('chat.workflow.noVerdict'))}</p>}
          {step.session && (
            <button
              type="button"
              onClick={() => openStepSession(run, Number(rawIndex), label(step.kind), `${label(step.kind)}, ${t('chat.workflow.round', { round: step.round })}`)}
              className="mt-3 cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-1 text-[12px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              {t('chat.workflow.openReviewerSession')}
            </button>
          )}
        </>
      )}
    </div>
  )
}
