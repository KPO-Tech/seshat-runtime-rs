import { Code } from '@renderer/components/ui/Code'
import { questionParts } from '@renderer/lib/questionText'
import { revealHidden } from '@renderer/lib/revealHidden'

/**
 * A question as it reads: its lines kept, and the code it holds (the command a card asks about) in a box of its own, in
 * code colours. The person decides by reading it, so characters that would hide or reorder text are shown as «U+XXXX».
 */
export function QuestionText({ question, className }: { question: string; className: string }) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {questionParts(question).map((part, index) =>
        part.kind === 'text' ? (
          <div key={index} className={`whitespace-pre-line break-words ${className}`}>
            {part.text}
          </div>
        ) : (
          <div
            key={index}
            className="max-h-[220px] overflow-auto rounded-md border border-app-border-subtle bg-[var(--code-bg)] px-3 py-2 font-['JetBrains_Mono','Fira_Code',monospace] text-[11.5px] font-normal leading-[1.55] [scrollbar-width:thin]"
          >
            <Code code={revealHidden(part.code)} language={part.language} />
          </div>
        ),
      )}
    </div>
  )
}
