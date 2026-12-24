import { Caution } from '@icon-park/react'
import type { ToolUseBlock } from '@renderer/api/types'
import { useUIStore } from '@renderer/stores/ui'
import { permissionSignature } from '@renderer/lib/permissionSignature'
import { revealHidden } from '@renderer/lib/revealHidden'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { fallbackApprovalDescription, languageForPath, toolIcon } from './helpers'
import { Code } from '@renderer/components/ui/Code'
import { isShellTool, shellCommand, shellLanguage } from './shellTools'
import { toolLabel } from './toolDisplay'
import { useTranslation } from 'react-i18next'

type Props = {
  tool: ToolUseBlock
  // remember, when true, is "Always Allow" instead of "Allow once" - it
  // rides the existing POST /permissions/{tool_use_id} call (as `remember`
  // in the body) rather than opening a second approval path. The backend
  // turns that into the classifier-recognized "always" signal, so this
  // grants for the rest of the session at the permission-engine level, not
  // just a local UI memory of "don't show this card again" (see
  // seshat-backend's query.go promptFn closure and broker.go's
  // PermissionDecision).
  onApprove?: (toolUseId: string, remember?: boolean) => void
  onDeny?: (toolUseId: string) => void
}

// Standalone card for a tool call awaiting user approval — rendered by
// MessageItem in place of ToolBlock for the awaiting_approval status (not
// embedded inside a tool's own expanded card). Calls the existing
// onApprove/onDeny props threaded down from Conversation.tsx's
// handlePermissionDecision (which POSTs to /permissions/{tool_use_id}) —
// does not make its own API call, to avoid a second, divergent approval path.
const ASKED_BY_MODE = 'the mode asks before tools that change things'

export function PermissionCard({ tool, onApprove, onDeny }: Props) {
  const { t } = useTranslation('chat')
  const rememberApproval = useUIStore((s) => s.rememberApproval)
  const said = tool._approval?.description || fallbackApprovalDescription(tool)
  // The engine words its reasons in English: the one the usual mode gives is said in the reader's language.
  const description = said === ASKED_BY_MODE ? t('chat.tools.permissionCard.modeAsks') : said
  // The person approves by reading: hidden and direction-changing characters are shown as «U+XXXX».
  const target = callTarget(tool)
  const snippet = revealHidden(commandSnippet(tool, target?.key))
  // In the colours of what it is: a shell's command, or the content of the file by its name.
  const language = isShellTool(tool.name)
    ? shellLanguage(tool)
    : target && snippet && typeof tool.input.content === 'string'
      ? languageForPath(target.value)
      : undefined

  function handleAlwaysAllow() {
    // Local memory is still useful as an instant, zero-round-trip UI
    // suppression for the exact-signature Ask case it already covered -
    // the durable, engine-level grant now comes from onApprove's remember
    // flag instead, which is what actually stops a Deny from recurring.
    rememberApproval(permissionSignature(tool.name, tool.input))
    onApprove?.(tool.id, true)
  }

  return (
    <div className="flex w-full flex-col gap-2.5 rounded-[11px] border border-[color-mix(in_srgb,var(--accent-warning)_30%,transparent)] bg-[color-mix(in_srgb,var(--accent-warning)_5%,transparent)] px-[11px] py-2.5">
      <div className="flex items-start gap-2.5">
        <div className="flex size-[30px] shrink-0 items-center justify-center rounded-[7px] bg-[color-mix(in_srgb,var(--accent-warning)_12%,transparent)] text-[var(--accent-warning)]">
          <Caution size={13} />
        </div>
        <div className="flex min-w-0 flex-1 flex-col gap-[3px]">
          <div className="text-[12px] font-bold leading-[1.4] text-app-text">
            {t('chat.tools.permissionCard.allowRun')} <span className="inline-flex items-center gap-[3px] text-app-text">{toolIcon(tool.name)}{toolLabel(tool.name)}</span>{t('chat.tools.permissionCard.allowRunEnd')}
          </div>
          <div className="text-[11px] leading-[1.5] text-app-text-muted">{description}</div>
          {/* What the call acts on (the file it writes, edits or deletes): what the person approves, before its content. */}
          {target && (
            <Tooltip label={target.value} side="bottom" multiline className="font-['JetBrains_Mono','Fira_Code',monospace]">
              <div className="truncate font-['JetBrains_Mono','Fira_Code',monospace] text-[11px] leading-[1.5] text-app-text">
                {revealHidden(target.value)}
              </div>
            </Tooltip>
          )}
        </div>
      </div>

      {snippet && (
        // The theme's code surface and colours: a fixed dark wash left the text unreadable on the light themes.
        <div className="overflow-hidden rounded-md border border-app-border-subtle bg-[var(--code-bg)]">
          <div className="max-h-[160px] overflow-y-auto px-2.5 py-2 font-['JetBrains_Mono','Fira_Code',monospace] text-[11px] font-normal leading-[1.55] [scrollbar-width:thin]">
            {language ? <Code code={snippet} language={language} /> : <pre className="m-0 whitespace-pre-wrap break-all font-[inherit] text-app-text-secondary">{snippet}</pre>}
          </div>
        </div>
      )}

      <div className="flex justify-end gap-1.5">
        {onDeny && (
          <button
            className="cursor-pointer whitespace-nowrap rounded-md border border-app-border-subtle bg-transparent px-[11px] py-1 text-[11px] font-semibold text-app-text-muted transition-all duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text"
            type="button"
            onClick={() => onDeny(tool.id)}
          >
            {t('chat.tools.permissionCard.deny')}
          </button>
        )}
        {onApprove && (
          <>
            {/* A danger is asked every time (27.2): there is no "always" for it. */}
            {!tool._approval?.eachTime && (
              <button
                className="cursor-pointer whitespace-nowrap rounded-md border border-app-border-subtle bg-transparent px-[11px] py-1 text-[11px] font-semibold text-app-text-muted transition-all duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text"
                type="button"
                onClick={handleAlwaysAllow}
              >
                {t('chat.tools.permissionCard.alwaysAllow')}
              </button>
            )}
            <button
              className="cursor-pointer whitespace-nowrap rounded-md border border-[rgba(var(--color-success-rgb),0.3)] bg-[rgba(var(--color-success-rgb),0.15)] px-[11px] py-1 text-[11px] font-semibold text-app-success transition-all duration-150 hover:border-[rgba(var(--color-success-rgb),0.5)] hover:bg-[rgba(var(--color-success-rgb),0.25)]"
              type="button"
              onClick={() => onApprove(tool.id)}
            >
              {t('chat.tools.permissionCard.allowOnce')}
            </button>
          </>
        )}
      </div>
    </div>
  )
}

// The fields that name what a call acts on, in the order they are looked for.
const TARGET_KEYS = ['path', 'file_path', 'filePath', 'notebook_path', 'target', 'destination', 'url'] as const

/** What the call acts on, when it names it: the file a write, an edit or a delete touches, the page a fetch reads. */
function callTarget(tool: ToolUseBlock): { key: string; value: string } | null {
  for (const key of TARGET_KEYS) {
    const value = tool.input[key]
    if (typeof value === 'string' && value.trim()) return { key, value }
  }
  return null
}

/** The body shown under the request: the command, else the content, else the first other field (never the target again). */
function commandSnippet(tool: ToolUseBlock, targetKey?: string): string {
  if (shellCommand(tool.input).trim()) return shellCommand(tool.input)
  if (typeof tool.input.content === 'string') return tool.input.content.slice(0, 400)
  const rest = Object.entries(tool.input).filter(([key]) => key !== targetKey)
  const first = rest[0]?.[1]
  if (typeof first === 'string') return first.slice(0, 400)
  if (rest.length === 0) return ''
  return JSON.stringify(Object.fromEntries(rest), null, 2).slice(0, 400)
}
