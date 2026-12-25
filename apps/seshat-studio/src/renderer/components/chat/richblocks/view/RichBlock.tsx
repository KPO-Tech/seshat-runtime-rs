import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { getDataRefResolver } from './dataRefs'
import { parseUi } from '../lang/parseUi'
import { RichBlockKeyContext } from './forms/FormContext'
import { blockHash } from './forms/formStorage'
import { NodeView } from './NodeView'
import { VarsProvider } from './vars/VarsContext'
import { RichLinkProvider, type LinkRenderer } from './links/richLinks'

type Props = {
  code: string
  streaming: boolean
  /** What to show when the block holds nothing drawable once it is complete: the raw text. */
  fallback: ReactNode
  /** How the answer that holds the block draws its links (a citation chip): the text inside components uses it too. */
  renderLink?: LinkRenderer
}

/** The program with the numbers its `data(...)` references name (see dataRefs.ts): null while they are read, the program itself when it holds none. */
function useResolvedCode(code: string, streaming: boolean): { code: string | null; error: string } {
  const resolver = getDataRefResolver()
  const needs = !streaming && resolver !== null && resolver.has(code)
  const [done, setDone] = useState<{ from: string; code: string; error: string } | null>(null)
  useEffect(() => {
    if (!needs || !resolver) return
    let live = true
    resolver
      .resolve(code)
      .then((resolved) => live && setDone({ from: code, code: resolved, error: '' }))
      .catch((failure) => live && setDone({ from: code, code, error: String(failure?.message ?? failure) }))
    return () => {
      live = false
    }
  }, [needs, code, resolver])
  if (!needs) return { code, error: '' }
  return done?.from === code ? { code: done.code, error: done.error } : { code: null, error: '' }
}

export function RichBlock({ code: asWritten, streaming, fallback, renderLink }: Props) {
  const resolved = useResolvedCode(asWritten, streaming)
  const code = resolved.code ?? ''
  const result = useMemo(() => (resolved.code === null ? { root: null, errors: [] } : parseUi(code, { streaming })), [resolved.code, code, streaming])
  // What a reader types in a form is kept under the text of the block, once it is complete.
  const blockKey = useMemo(() => (streaming ? undefined : blockHash(code)), [code, streaming])

  if (resolved.error) return <div className="my-3 rounded-lg border border-dashed border-app-border-subtle px-3 py-2 text-xs text-app-text-muted">{resolved.error}</div>
  if (!result.root) {
    if (streaming || resolved.code === null) return <div aria-hidden="true" className="my-3 h-16 animate-pulse rounded-lg bg-app-surface" />
    return <>{fallback}</>
  }
  return (
    <div className="seshat-ui my-4" data-ui-errors={result.errors.length > 0 ? result.errors.length : undefined}>
      <RichBlockKeyContext.Provider value={blockKey}>
        <RichLinkProvider render={renderLink}>
          <VarsProvider root={result.root}>
            <NodeView node={result.root} />
          </VarsProvider>
        </RichLinkProvider>
      </RichBlockKeyContext.Provider>
    </div>
  )
}
