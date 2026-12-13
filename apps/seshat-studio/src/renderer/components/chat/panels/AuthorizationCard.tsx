import { Caution } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { Code } from '@renderer/components/ui/Code'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import type { PendingAuthorization } from '@renderer/lib/authorization'
import { revealHidden } from '@renderer/lib/revealHidden'

type Props = {
  asked: PendingAuthorization
  onAnswer: (promptId: string, label: string) => void
}

const MONO = "font-['JetBrains_Mono','Fira_Code',monospace]"
const PLAIN =
  'cursor-pointer whitespace-nowrap rounded-md border border-app-border-subtle bg-transparent px-[11px] py-1 text-[11px] font-semibold text-app-text-muted transition-all duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text'
const ALLOW =
  'cursor-pointer whitespace-nowrap rounded-md border border-[rgba(var(--color-success-rgb),0.3)] bg-[rgba(var(--color-success-rgb),0.15)] px-[11px] py-1 text-[11px] font-semibold text-app-success transition-all duration-150 hover:border-[rgba(var(--color-success-rgb),0.5)] hover:bg-[rgba(var(--color-success-rgb),0.25)]'

// A permission the host asks for itself, docked above the message box and drawn as the approval of a call is: what is
// asked, the exact places or the whole code, the reason the agent gave, what allowing it means, and the buttons. No
// free answer: it is allowed or not.
export function AuthorizationCard({ asked, onAnswer }: Props) {
  const { t } = useTranslation('chat')
  const { about } = asked
  const key = (name: string) => `chat.panels.authorizationCard.${name}`
  const titles = { places: 'places', outside_sandbox: 'outsideSandbox', browser_code: 'browserCode', card_done: 'cardDone', milestone_reached: 'milestoneReached' } as const
  const title = t(key(titles[about.kind]))
  const warnings =
    about.kind === 'places'
      ? [about.runsLater && t(key('runsLater')), about.shared && t(key('shared'))].filter((line): line is string => Boolean(line))
      : about.kind === 'card_done' || about.kind === 'milestone_reached'
        ? []
        : [about.kind === 'outside_sandbox' ? t(key('runsAsYou')) : t(key('browserRunsAsYou'))]
  const allowLabel = about.kind === 'places' ? 'forTurn' : about.kind === 'card_done' ? 'markDone' : about.kind === 'milestone_reached' ? 'markReached' : 'runOnce'
  // The person allows by reading: hidden and direction-changing characters are shown as «U+XXXX».
  const reason = about.reason ? revealHidden(about.reason) : null
  const answer = (label: string) => () => onAnswer(asked.promptId, label)

  return (
    <div
      role="group"
      aria-label={title}
      className="mx-auto mb-2.5 flex w-[min(780px,calc(100%-32px))] shrink-0 flex-col gap-2.5 rounded-[11px] border border-[color-mix(in_srgb,var(--accent-warning)_30%,transparent)] bg-[color-mix(in_srgb,var(--accent-warning)_5%,var(--surface-root))] px-[11px] py-2.5"
    >
      <div className="flex items-start gap-2.5">
        <div className="flex size-[30px] shrink-0 items-center justify-center rounded-[7px] bg-[color-mix(in_srgb,var(--accent-warning)_12%,transparent)] text-[var(--accent-warning)]">
          <Caution size={13} />
        </div>
        <div className="flex min-w-0 flex-1 flex-col gap-[3px]">
          <div className="text-[12px] font-bold leading-[1.4] text-app-text">{title}</div>
          {/* Which card, before why the agent says it is done. */}
          {(about.kind === 'card_done' || about.kind === 'milestone_reached') && (
            <div className="break-words text-[12px] font-semibold leading-[1.5] text-app-text">{revealHidden(about.title)}</div>
          )}
          {reason && <div className="whitespace-pre-wrap break-words text-[11px] leading-[1.5] text-app-text-muted">{reason}</div>}
          {about.kind === 'places' && (
            <ul className="m-0 mt-0.5 flex max-h-[140px] list-none flex-col gap-0.5 overflow-y-auto p-0 [scrollbar-width:thin]">
              {about.places.map((place) => (
                <li key={`${place.path}:${place.write}`} className="flex items-baseline gap-3 text-[11px] leading-[1.5]">
                  {/* The whole path: a place is allowed by its exact name, so it wraps and is never cut. */}
                  <span className={`min-w-0 flex-1 break-all text-app-text ${MONO}`}>{revealHidden(place.path)}</span>
                  <span className={`shrink-0 ${place.write ? 'font-semibold text-[var(--accent-warning)]' : 'text-app-text-muted'}`}>
                    {place.write ? t(key('readAndChange')) : t(key('read'))}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>

      {(about.kind === 'outside_sandbox' || about.kind === 'browser_code') && (
        <div className="overflow-hidden rounded-md border border-app-border-subtle bg-[var(--code-bg)]">
          <div className={`max-h-[220px] overflow-y-auto px-2.5 py-2 text-[11px] font-normal leading-[1.55] [scrollbar-width:thin] ${MONO}`}>
            <Code code={revealHidden(about.code)} language={about.language === 'sh' ? 'bash' : about.language} />
          </div>
        </div>
      )}

      {warnings.map((line) => (
        <div key={line} className="text-[11px] leading-[1.5] text-[var(--accent-warning)]">
          {line}
        </div>
      ))}

      <div className="flex flex-wrap justify-end gap-1.5">
        <button type="button" className={PLAIN} onClick={answer(asked.deny)}>
          {t(key('deny'))}
        </button>
        {asked.allowConversation && (
          <Tooltip label={t(key('forConversationHint'))}>
            <button type="button" className={PLAIN} onClick={answer(asked.allowConversation)}>
              {t(key('forConversation'))}
            </button>
          </Tooltip>
        )}
        {asked.allowAlways && (
          <Tooltip label={t(key('forAlwaysHint'))}>
            <button type="button" className={PLAIN} onClick={answer(asked.allowAlways)}>
              {t(key('forAlways'))}
            </button>
          </Tooltip>
        )}
        <button type="button" className={ALLOW} onClick={answer(asked.allow)}>
          {t(key(allowLabel))}
        </button>
      </div>
    </div>
  )
}
