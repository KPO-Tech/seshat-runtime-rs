import { memo, type CSSProperties } from 'react'
import { Prism as SyntaxHighlighter } from 'react-syntax-highlighter'
import { codeTheme } from '@renderer/lib/codeTheme'
import { codeParts } from '@renderer/lib/heredoc'

// The box is the caller's: its size, its font, its background. Only the colours are added here.
const BARE: CSSProperties = { margin: 0, padding: 0, background: 'transparent', fontSize: 'inherit', lineHeight: 'inherit', overflow: 'visible' }
const WRAPPED: CSSProperties = { whiteSpace: 'pre-wrap', wordBreak: 'break-word', fontFamily: 'inherit' }
const ONE_LINE: CSSProperties = { whiteSpace: 'pre', fontFamily: 'inherit' }

/**
 * A piece of code in the theme's code colours (see lib/codeTheme): as a block whose long lines wrap, or `inline`, on the
 * one line of a row. Drawn again only when its text changes.
 */
export const Code = memo(function Code({ code, language, inline = false }: { code: string; language: string; inline?: boolean }) {
  // On one line there is no room for a program to be told apart from the command that runs it.
  const parts = inline ? [{ language, code }] : codeParts(code, language)
  return (
    <>
      {parts.map((part, index) => (
        <SyntaxHighlighter
          key={index}
          language={part.language}
          style={codeTheme as never}
          PreTag={inline ? 'span' : 'div'}
          customStyle={BARE}
          codeTagProps={{ style: inline ? ONE_LINE : WRAPPED }}
        >
          {part.code}
        </SyntaxHighlighter>
      ))}
    </>
  )
})
