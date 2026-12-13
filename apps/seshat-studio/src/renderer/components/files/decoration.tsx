// What marks an entry of a tree of files, as an editor marks changes: the colour of its name, a letter for a file, a
// dot for a folder.
import type { Tone } from '@renderer/lib/folderChanges'

export type Decoration = {
  tone: Tone
  /** A file's letter; a folder has a dot instead. */
  letter?: string
  /** Said in the letter's or the dot's bubble. */
  label: string
}

export const TONE_TEXT: Record<Tone, string> = {
  new: 'text-[var(--accent-success)]',
  changed: 'text-[var(--accent-warning)]',
  removed: 'text-[var(--accent-danger)]',
}

const TONE_DOT: Record<Tone, string> = {
  new: 'bg-[var(--accent-success)]',
  changed: 'bg-[var(--accent-warning)]',
  removed: 'bg-[var(--accent-danger)]',
}

/** An entry's name with its mark. */
export function Decorated({ name, decoration }: { name: string; decoration?: Decoration }) {
  if (!decoration) return <span className="truncate">{name}</span>
  const { tone, letter, label } = decoration
  return (
    <>
      <span className={`truncate ${TONE_TEXT[tone]} ${tone === 'removed' && letter ? 'line-through' : ''}`}>{name}</span>
      {letter ? (
        <span className={`ml-auto shrink-0 pl-1 font-mono text-[11px] font-bold ${TONE_TEXT[tone]}`} title={label} aria-label={label} role="img">
          {letter}
        </span>
      ) : (
        <span className={`ml-auto size-[7px] shrink-0 rounded-full ${TONE_DOT[tone]}`} title={label} aria-label={label} role="img" />
      )}
    </>
  )
}
