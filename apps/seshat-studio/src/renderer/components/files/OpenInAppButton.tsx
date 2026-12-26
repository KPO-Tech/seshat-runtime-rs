import { FileIcon } from '@renderer/components/ui/FileIcon'

/** Hands a file to the program that owns its format: the icon of that format, the words in its tooltip. */
export function OpenInAppButton({ path, label, onClick, className = '' }: { path: string; label: string; onClick: () => void; className?: string }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      title={label}
      className={`flex size-[22px] shrink-0 cursor-pointer items-center justify-center rounded-md border border-app-border-subtle bg-app-surface p-0 hover:bg-[var(--surface-hover)] ${className}`}
    >
      <FileIcon path={path} size={14} />
    </button>
  )
}
