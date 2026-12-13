import { useRef, useEffect, useState, useCallback } from 'react'
import { cx, NOTICE_CSS, TOOL_ICON_CSS } from './chatInputStyles'
import type { ChatInputProps } from './composerTypes'
import { Plus, FolderClose, AtSign, Voice, Send, CheckCorrect, LoadingOne, Browser, SettingTwo } from '@icon-park/react'
import { AttachmentThumb } from '../attachments/AttachmentThumb'
import { PASTE_AS_FILE_THRESHOLD, nextPastedTextFilename } from './pastedTextFilename'
import { api, ApiError } from '@renderer/api/client'
import type { Corpus } from '@renderer/api/types'
import { startWavRecording, type WavRecording } from '@renderer/lib/wavRecorder'
import { SelectorPill, SelectorMenu } from '@renderer/components/ui/SelectorPill'
import { WindowCloseIcon } from '@renderer/components/ui/WindowControlIcon'
import { edition } from '@renderer/lib/edition'
import { MENU_ROW_HEIGHT, MENU_VISIBLE_ROWS, useMenuPlacement } from './useMenuPlacement'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'

type SkillOption = { Name: string; DisplayName: string; Description: string; Source: string; UserInvocable?: boolean; IsHidden?: boolean }

const EXECUTION_CYCLE: Array<'execute' | 'plan'> = ['execute', 'plan']
/** The lines the message box shows before it scrolls. */
const MAX_VISIBLE_LINES = 5

const EXECUTION_LABEL: Record<'execute' | 'plan', string> = { execute: 'Execute', plan: 'Plan' }

export function ChatInput({
  value,
  onChange,
  onSend,
  onStop,
  placeholder = 'Send a message...',
  maxHeight,
  size = 'default',
  isStreaming = false,
  statusText,
  showInlineStatus = true,
  selectedCorpusId,
  onCorpusChange,
  projectPath,
  onProjectChange,
  projectLocked = false,
  autoFocus = false,
  attachments = [],
  onAttachFiles,
  onRemoveAttachment,
  isUploadingAttachments = false,
  attachmentError,
  providerLabel = 'Provider',
  modelLabel = 'Model',
  modelIcon,
  onProviderClick,
  onModelClick,
  providerOptions,
  modelOptions,
  selectedProviderId,
  selectedModelId,
  onProviderSelect,
  onModelSelect,
  providerDisabled = false,
  modelDisabled = false,
  modelError,
  onModelRetry,
  modelMenuPlacement = 'up',
  executionMode,
  onExecutionModeChange,
}: ChatInputProps) {
  const { t } = useTranslation('chat')
  const textareaRef = useRef<HTMLTextAreaElement>(null)
  const selectorsRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (autoFocus) textareaRef.current?.focus()
  }, [autoFocus])
  const [openSelector, setOpenSelector] = useState<'provider' | 'model' | null>(null)
  const hasProviderMenu = !!providerOptions?.length && !!onProviderSelect
  const hasModelMenu = !!modelOptions?.length && !!onModelSelect
  const showProviderSelector = Boolean(hasProviderMenu || onProviderClick || providerLabel !== 'Provider')
  const fileInputRef = useRef<HTMLInputElement>(null)
  const [skills, setSkills] = useState<SkillOption[]>([])
  const [slashIdx, setSlashIdx] = useState(0)
  const dropdownRef = useRef<HTMLDivElement>(null)
  const composerRef = useRef<HTMLDivElement>(null)
  const [corpora, setCorpora] = useState<Corpus[]>([])
  const [corpusLoadError, setCorpusLoadError] = useState(false)
  const [corpusDropdownOpen, setCorpusDropdownOpen] = useState(false)
  const corpusDropdownRef = useRef<HTMLDivElement>(null)
  const [recordingState, setRecordingState] = useState<'idle' | 'recording' | 'transcribing'>('idle')
  const [recordError, setRecordError] = useState<string | null>(null)
  const wavRecordingRef = useRef<WavRecording | null>(null)
  const micStreamRef = useRef<MediaStream | null>(null)
  const canSend = value.trim().length > 0 || attachments.length > 0

  const loadCorpora = useCallback(() => {
    setCorpusLoadError(false)
    api.get<{ corpora: Corpus[] }>('/corpora')
      .then(d => setCorpora(d.corpora ?? []))
      .catch(() => setCorpusLoadError(true))
  }, [])

  useEffect(() => {
    api.get<{ skills: SkillOption[] }>('/skills')
      .then(d => setSkills((d.skills ?? []).filter(s => s.Source !== 'mcp' && s.UserInvocable !== false && !s.IsHidden)))
      .catch(() => {})
    if (edition.knowledge) loadCorpora()
  }, [loadCorpora])

  // Release the mic if the component unmounts mid-recording.
  useEffect(() => {
    return () => {
      micStreamRef.current?.getTracks().forEach((track) => track.stop())
    }
  }, [])

  async function handleMicClick() {
    if (recordingState === 'transcribing') return

    if (recordingState === 'recording') {
      setRecordingState('transcribing')
      const blob = await wavRecordingRef.current?.stop()
      wavRecordingRef.current = null
      micStreamRef.current?.getTracks().forEach((track) => track.stop())
      micStreamRef.current = null

      if (!blob || blob.size <= 44) {
        // Nothing but the WAV header was captured.
        setRecordingState('idle')
        return
      }
      try {
        const form = new FormData()
        form.append('audio', blob, 'recording.wav')
        const result = await api.upload<{ text: string }>('/transcribe', form)
        if (result.text) {
          onChange(value.trim() ? `${value.trim()} ${result.text}` : result.text)
        }
      } catch (err) {
        setRecordError(err instanceof ApiError ? err.message : 'Transcription failed.')
      } finally {
        setRecordingState('idle')
      }
      return
    }

    setRecordError(null)
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true })
      micStreamRef.current = stream
      wavRecordingRef.current = startWavRecording(stream)
      setRecordingState('recording')
    } catch {
      setRecordError('Microphone access was denied.')
    }
  }

  // Close corpus dropdown on outside click
  useEffect(() => {
    if (!corpusDropdownOpen) return
    function onDown(e: MouseEvent) {
      if (!corpusDropdownRef.current?.contains(e.target as Node)) setCorpusDropdownOpen(false)
    }
    document.addEventListener('mousedown', onDown)
    return () => document.removeEventListener('mousedown', onDown)
  }, [corpusDropdownOpen])

  // Close provider/model dropdown on outside click
  useEffect(() => {
    if (!openSelector) return
    function onDown(e: MouseEvent) {
      if (!selectorsRef.current?.contains(e.target as Node)) setOpenSelector(null)
    }
    document.addEventListener('mousedown', onDown)
    return () => document.removeEventListener('mousedown', onDown)
  }, [openSelector])

  function handleProviderTrigger() {
    if (providerDisabled) return
    if (hasProviderMenu) {
      setOpenSelector((current) => (current === 'provider' ? null : 'provider'))
      return
    }
    onProviderClick?.()
  }

  function handleModelTrigger() {
    if (modelDisabled) return
    if (hasModelMenu) {
      setOpenSelector((current) => (current === 'model' ? null : 'model'))
      return
    }
    onModelClick?.()
  }

  const selectedCorpus = corpora.find(c => c.id === selectedCorpusId) ?? null
  const projectLabel = projectPath ? projectPath.split(/[\\/]/).filter(Boolean).pop() ?? projectPath : null

  useEffect(() => {
    const el = textareaRef.current
    if (!el) return
    if (!value) el.style.height = 'auto'
  }, [value])

  // Slash autocomplete state
  const slashMatch = /^\/(\S*)$/.exec(value.trimStart())
  const slashQuery = slashMatch ? slashMatch[1].toLowerCase() : null
  const showSlash = slashQuery !== null
  const filtered = showSlash
    ? skills.filter(s =>
        (s.Name || '').toLowerCase().startsWith(slashQuery) ||
        (s.DisplayName || '').toLowerCase().startsWith(slashQuery)
      ).slice(0, 8)
    : []

  const slashPlacement = useMenuPlacement(showSlash && filtered.length > 0, composerRef, Math.min(filtered.length, MENU_VISIBLE_ROWS) * MENU_ROW_HEIGHT + 2)
  const corpusRows = corpusLoadError || corpora.length === 0 ? 1.5 : Math.min(corpora.length, MENU_VISIBLE_ROWS)
  const corpusPlacement = useMenuPlacement(corpusDropdownOpen, corpusDropdownRef, 34 + corpusRows * MENU_ROW_HEIGHT)

  // The highlighted skill stays in view when the keys move past the fourth row.
  useEffect(() => {
    dropdownRef.current?.children[slashIdx]?.scrollIntoView({ block: 'nearest' })
  }, [slashIdx, showSlash])

  const selectSkill = useCallback((skill: SkillOption) => {
    onChange(`/${skill.Name} `)
    setSlashIdx(0)
    setTimeout(() => textareaRef.current?.focus(), 0)
  }, [onChange])

  // The box grows with its text up to MAX_VISIBLE_LINES lines, then scrolls: its limit is the height of five lines of its own text (an
  // explicit `maxHeight` only lowers it).
  const resize = useCallback(() => {
    const el = textareaRef.current
    if (!el) return
    el.style.height = 'auto'
    const style = getComputedStyle(el)
    const fontSize = Number.parseFloat(style.fontSize) || 14
    const lineHeight = Number.parseFloat(style.lineHeight) || fontSize * 1.55
    const limit = Math.round(lineHeight * MAX_VISIBLE_LINES)
    el.style.height = `${Math.min(el.scrollHeight, maxHeight ? Math.min(limit, maxHeight) : limit)}px`
  }, [maxHeight])

  function handleInput() {
    resize()
  }

  // A text set from outside (a draft that comes back, a pasted text, a suggestion) is measured too, not only what is typed.
  useEffect(() => {
    resize()
  }, [value, resize])

  function handlePaste(e: React.ClipboardEvent<HTMLTextAreaElement>) {
    // A file copied from a file manager (e.g. Explorer) lands in
    // clipboardData.files - attach it the same way as the file picker,
    // instead of pasting its path as text.
    const files = e.clipboardData.files
    if (files.length > 0) {
      e.preventDefault()
      void onAttachFiles?.(files)
      return
    }
    const text = e.clipboardData.getData('text/plain')
    if (text.length <= PASTE_AS_FILE_THRESHOLD) return
    e.preventDefault()
    const file = new File([text], nextPastedTextFilename(attachments), { type: 'text/plain' })
    const transfer = new DataTransfer()
    transfer.items.add(file)
    void onAttachFiles?.(transfer.files)
  }

  function handleKeyDown(e: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (showSlash && filtered.length > 0) {
      if (e.key === 'ArrowDown') { e.preventDefault(); setSlashIdx(i => (i + 1) % filtered.length); return }
      if (e.key === 'ArrowUp')   { e.preventDefault(); setSlashIdx(i => (i - 1 + filtered.length) % filtered.length); return }
      if (e.key === 'Tab' || (e.key === 'Enter' && filtered.length > 0 && !e.shiftKey)) {
        e.preventDefault()
        selectSkill(filtered[slashIdx])
        return
      }
      if (e.key === 'Escape') { onChange(''); return }
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      if (isStreaming) return
      if (canSend) onSend()
    }
  }

  // Reset selected index when filter changes
  useEffect(() => { setSlashIdx(0) }, [slashQuery])

  return (
    <div ref={composerRef} className={cx("relative border border-app-border-subtle bg-[color-mix(in_srgb,var(--surface-panel)_92%,var(--surface-root))] shadow-[0_14px_34px_rgba(31,27,23,0.09)] transition-[border-color,box-shadow] duration-[180ms] ease-in-out focus-within:border-[color-mix(in_srgb,var(--accent-primary)_42%,var(--border-soft))] focus-within:shadow-[0_18px_42px_rgba(31,27,23,0.12),0_0_0_2px_color-mix(in_srgb,var(--accent-primary)_14%,transparent)]", size === 'large' ? 'rounded-[20px] px-4 pb-3 pt-3.5' : 'rounded-[18px] px-3.5 pb-2.5 pt-3')}>
      {showSlash && filtered.length > 0 && (
        <div
          className={cx(
            'absolute inset-x-0 z-[200] overflow-y-auto overflow-x-hidden rounded-[10px] border border-[var(--border-strong)] bg-app-bg shadow-[0_8px_32px_rgba(0,0,0,0.18)]',
            slashPlacement === 'up' ? 'bottom-[calc(100%+8px)]' : 'top-[calc(100%+8px)]',
          )}
          style={{ maxHeight: MENU_VISIBLE_ROWS * MENU_ROW_HEIGHT + 2 }}
          ref={dropdownRef}
        >
          {filtered.map((sk, i) => (
            <button
              key={sk.Name}
              className={cx(
                'flex h-10 w-full shrink-0 cursor-pointer items-center gap-2.5 border-0 bg-none px-3 text-left transition-colors duration-100',
                i === slashIdx && 'bg-app-surface',
              )}
              onMouseDown={e => { e.preventDefault(); selectSkill(sk) }}
              onMouseEnter={() => setSlashIdx(i)}
            >
              <span className="shrink-0 font-mono text-[13px] font-bold text-[var(--accent-text)]">/{sk.Name}</span>
              {sk.Description && <span className="truncate text-[12px] text-app-text-muted">{sk.Description}</span>}
            </button>
          ))}
        </div>
      )}

      {/* Corpus chip */}
      {selectedCorpus && onCorpusChange && (
        <div className="mb-2 inline-flex items-center gap-1.5 rounded-[7px] border border-[rgba(239,124,47,0.3)] bg-[rgba(239,124,47,0.1)] py-[3px] pl-1.5 pr-2 text-[12px] font-semibold text-[var(--accent-text)]">
          <span className="text-[13px] leading-none">@</span>
          <span className="max-w-[200px] truncate">{selectedCorpus.name}</span>
          <button
            className="flex items-center rounded-[3px] border-0 bg-none p-px text-inherit opacity-70 hover:opacity-100"
            onMouseDown={e => { e.preventDefault(); onCorpusChange(null) }}
            aria-label={t('chat.composer.chatInput.removeKnowledgeBase')}
          >
            <WindowCloseIcon />
          </button>
        </div>
      )}

      {attachments.length > 0 && (
        <div className="mb-2.5 flex flex-nowrap gap-2 overflow-x-auto px-0.5 py-[5px]">
          {attachments.map((file) => (
            <AttachmentThumb key={file.id} file={file} size={56} onRemove={onRemoveAttachment} />
          ))}
        </div>
      )}

      {(attachmentError || modelError || recordError) && (
        <div className="mb-2 flex flex-col gap-1" aria-live="polite">
          {attachmentError && <div className={NOTICE_CSS}>{attachmentError}</div>}
          {recordError && <div className={NOTICE_CSS}>{recordError}</div>}
          {modelError && (
            <div className={NOTICE_CSS}>
              <span>{modelError}</span>
              {onModelRetry && (
                <button
                  type="button"
                  className="ml-auto shrink-0 cursor-pointer rounded-app-sm border border-[rgba(var(--color-error-rgb),0.2)] bg-transparent px-[7px] py-0.5 font-bold text-app-error [font-family:inherit] [font-size:inherit] [line-height:inherit] hover:bg-[rgba(var(--color-error-rgb),0.08)]"
                  onClick={onModelRetry}
                >
                  {t('chat.composer.chatInput.retry')}
                </button>
              )}
            </div>
          )}
        </div>
      )}

      <textarea
        ref={textareaRef}
        className={cx('w-full resize-none overflow-y-auto border-0 bg-transparent text-app-text outline-none [font-family:inherit] placeholder:text-app-text-muted', size === 'large' ? 'min-h-[56px] text-[14px] leading-[1.6]' : 'min-h-5 text-[13px] leading-[1.55]')}
        placeholder={placeholder}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onInput={handleInput}
        onKeyDown={handleKeyDown}
        onPaste={handlePaste}
        rows={size === 'large' ? 2 : 1}
      />

      <div className="mt-2.5 flex items-center justify-between gap-2.5" ref={selectorsRef}>
        <div className="flex min-w-0 flex-1 items-center gap-1.5">
          <button
            className="flex size-7 items-center justify-center rounded-[7px] border-0 bg-transparent p-0 text-app-text-muted transition-[color,transform] duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text-secondary disabled:cursor-progress disabled:opacity-55"
            type="button"
            aria-label={t('chat.composer.chatInput.attachFiles')}
            disabled={isUploadingAttachments}
            onClick={() => fileInputRef.current?.click()}
          >
            <Plus size={18} />
          </button>
          <input
            ref={fileInputRef}
            className="hidden"
            type="file"
            multiple
            onChange={e => {
              const files = e.currentTarget.files
              if (files && files.length > 0) void onAttachFiles?.(files)
              e.currentTarget.value = ''
            }}
          />
          <div className="flex min-w-0 max-w-[180px] items-center gap-1">
            <button
              className={cx(TOOL_ICON_CSS, projectPath && '!text-[var(--accent-text)]')}
              aria-label={projectPath ? t('chat.composer.chatInput.project', { path: projectPath }) : t('chat.composer.chatInput.setProjectFolder')}
              disabled={projectLocked}
              onClick={async () => {
                const result = await native?.dialog?.openDirectory?.()
                if (result && !result.canceled && result.filePaths?.length) {
                  onProjectChange?.(result.filePaths[0])
                }
              }}
            >
              <FolderClose size={13} />
            </button>
            {projectLabel && (
              <>
                <span className="truncate text-[12px] text-app-text-secondary" title={projectPath}>{projectLabel}</span>
                {!projectLocked && (
                  <button
                    className="flex items-center border-0 bg-transparent p-0.5 text-app-text-muted hover:text-app-text-secondary"
                    aria-label={t('chat.composer.chatInput.clearProjectFolder')}
                    onMouseDown={(e) => { e.preventDefault(); onProjectChange?.('') }}
                  >
                    <WindowCloseIcon />
                  </button>
                )}
              </>
            )}
          </div>
          {edition.knowledge && <div className="relative" ref={corpusDropdownRef}>
            <button
              className={cx(TOOL_ICON_CSS, selectedCorpusId && '!text-[var(--accent-text)]')}
              aria-label={t('chat.composer.chatInput.attachKnowledgeBase')}
              onClick={() => setCorpusDropdownOpen(v => !v)}
            >
              <AtSign size={13} />
            </button>
            {corpusDropdownOpen && (
              <div className={cx('absolute left-0 z-[200] flex max-w-[280px] min-w-[220px] flex-col overflow-hidden rounded-[10px] border border-[var(--border-strong)] bg-app-bg shadow-[0_8px_28px_rgba(0,0,0,0.18)]', corpusPlacement === 'up' ? 'bottom-[calc(100%+8px)]' : 'top-[calc(100%+8px)]')}>
                <div className="border-b border-app-border-subtle px-3.5 pb-1.5 pt-2 text-[11px] font-extrabold uppercase tracking-[0.06em] text-app-text-muted">{t('chat.composer.chatInput.knowledgeBases')}</div>
                {corpusLoadError ? (
                  <div className="flex flex-col items-start gap-1.5 p-3.5 text-[13px] text-app-text-muted">
                    <span>{t('chat.composer.chatInput.couldnTLoadKnowledgeBases')}</span>
                    <button type="button" onClick={loadCorpora} className="font-semibold text-[var(--accent-text)] hover:underline">
                      {t('chat.composer.chatInput.retry')}
                    </button>
                  </div>
                ) : corpora.length === 0 ? (
                  <div className="p-3.5 text-[13px] text-app-text-muted">{t('chat.composer.chatInput.noKnowledgeBasesFound')}</div>
                ) : (
                  <div className="overflow-y-auto" style={{ maxHeight: MENU_VISIBLE_ROWS * MENU_ROW_HEIGHT }}>
                {corpora.map(c => {
                  const selected = c.id === selectedCorpusId
                  return (
                    <button
                      key={c.id}
                      className={cx(
                        'flex h-10 w-full shrink-0 cursor-pointer items-center justify-between gap-2 border-0 bg-none px-3.5 text-left text-[13px] text-app-text transition-colors duration-100 hover:bg-app-surface',
                        selected && 'bg-app-surface',
                      )}
                      onMouseDown={e => {
                        e.preventDefault()
                        onCorpusChange?.(c.id === selectedCorpusId ? null : c.id)
                        setCorpusDropdownOpen(false)
                      }}
                    >
                      <span className={cx('min-w-0 truncate', selected && 'font-bold text-[var(--accent-text)]')}>{c.name}</span>
                      {c.chunk_count > 0 && <span className="whitespace-nowrap text-[11px] text-app-text-muted">{t('chat.composer.chatInput.chunks', { count: c.chunk_count })}</span>}
                    </button>
                  )
                })}
                  </div>
                )}
              </div>
            )}
          </div>}
          <div className="relative min-w-0 max-w-[min(240px,32vw)]">
            <SelectorPill
              label={modelLabel}
              icon={modelIcon ?? (hasModelMenu ? <CheckCorrect size={12} /> : <SettingTwo size={12} />)}
              onClick={handleModelTrigger}
              disabled={modelDisabled}
              active={openSelector === 'model'}
              className="h-7 max-w-full !gap-1.5 !px-[9px] !py-0"
            />
            {openSelector === 'model' && modelOptions && onModelSelect && (
              <SelectorMenu
                placement={modelMenuPlacement}
                className="min-w-[330px]"
                searchable
                options={modelOptions}
                selectedId={selectedModelId}
                onSelect={(id) => {
                  setOpenSelector(null)
                  onModelSelect(id)
                }}
              />
            )}
          </div>
          {onExecutionModeChange && (
            <button
              className={cx(
                'flex h-7 shrink-0 cursor-pointer items-center gap-[5px] rounded-app-md border-0 bg-transparent px-2 text-[11px] font-semibold transition-colors duration-150 hover:bg-[var(--surface-hover)]',
                executionMode === 'plan' ? 'text-[#60a5fa]' : 'text-[var(--accent-text)]',
              )}
              onClick={() => {
                const current = executionMode === 'plan' ? 'plan' : 'execute'
                const currentIndex = EXECUTION_CYCLE.indexOf(current)
                onExecutionModeChange(EXECUTION_CYCLE[(currentIndex + 1) % EXECUTION_CYCLE.length])
              }}
              type="button"
            >
              <span className={cx('size-[5px] shrink-0 rounded-full', executionMode === 'plan' ? 'bg-[#60a5fa]' : 'bg-[var(--accent-primary)]')} />
              <span>{EXECUTION_LABEL[executionMode === 'plan' ? 'plan' : 'execute']}</span>
            </button>
          )}
          {showInlineStatus && isStreaming && (
            <div className="flex min-w-0 max-w-[320px] items-center gap-[7px] text-[12px] text-app-text-secondary" aria-live="polite">
              <LoadingOne size={14} className="animate-[spin_0.9s_linear_infinite]" />
              <span className="truncate">{statusText || t('chat.composer.chatInput.running')}</span>
            </div>
          )}
        </div>

        <div className="flex min-w-0 shrink-0 items-center gap-1.5">
          {showProviderSelector && (
            <div className="relative">
              <SelectorPill
                label={providerLabel}
                icon={<Browser size={12} />}
                onClick={handleProviderTrigger}
                disabled={providerDisabled}
                active={openSelector === 'provider'}
              />
              {openSelector === 'provider' && providerOptions && onProviderSelect && (
                <SelectorMenu
                  placement="up"
                  options={providerOptions}
                  selectedId={selectedProviderId}
                  onSelect={(id) => {
                    setOpenSelector(null)
                    onProviderSelect(id)
                  }}
                />
              )}
            </div>
          )}
          {/* Dictation sends audio to /transcribe, which the host does not have yet (edition.media). */}
          {edition.media && (
            <button
              className={cx(
                'flex h-7 w-6 items-center justify-center rounded-[7px] border-0 bg-transparent p-0 text-app-text-muted transition-colors duration-150 hover:text-app-text-secondary disabled:cursor-progress disabled:opacity-55',
                recordingState === 'recording' && '![animation:pulse-opacity_1.2s_ease-in-out_infinite] !text-app-error',
              )}
              type="button"
              aria-label={
                recordingState === 'recording'
                  ? t('chat.composer.chatInput.stopRecording')
                  : recordingState === 'transcribing'
                    ? t('chat.composer.chatInput.transcribing')
                    : t('chat.composer.chatInput.recordAVoiceMessage')
              }
              disabled={recordingState === 'transcribing'}
              onClick={() => void handleMicClick()}
            >
              {recordingState === 'transcribing'
                ? <LoadingOne size={13} className="animate-[spin_0.9s_linear_infinite]" />
                : <Voice size={13} />}
            </button>
          )}
          {isStreaming ? (
            <button
              className="flex size-[30px] items-center justify-center rounded-[9px] border border-[var(--accent-hover)] bg-[var(--accent-subtle)] text-[var(--accent-text)] transition-all duration-200 hover:bg-[var(--accent-hover)]"
              onClick={onStop}
              type="button"
              aria-label={t('chat.composer.chatInput.stop')}
            >
              <WindowCloseIcon size={14} />
            </button>
          ) : (
            <button
              className={cx(
                'flex size-[30px] items-center justify-center rounded-[9px] border-0 transition-all duration-200',
                canSend
                  ? 'cursor-pointer bg-[var(--accent-primary)] text-app-on-primary hover:-translate-y-px hover:bg-[var(--accent-hover)]'
                  : 'cursor-not-allowed bg-[color-mix(in_srgb,var(--surface-panel)_82%,var(--surface-root))] text-app-text-muted',
              )}
              onClick={() => canSend && onSend()}
              type="button"
            >
              <Send size={14} theme={canSend ? 'filled' : 'outline'} />
            </button>
          )}
        </div>
      </div>
    </div>
  )
}
