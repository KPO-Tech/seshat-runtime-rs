// Analytics (phase 32, A5): wires the data references of rich blocks to the host's stored results. The project is the one whose query
// the page last drew (a result id belongs to a project; the model names only the result).
import { api } from '@renderer/api/client'
import { setDataRefResolver } from '@renderer/components/chat/richblocks/view/dataRefs'
import { hasRefs, resultsNamed, substitute } from './dataRefs'
import type { StoredResult } from './resultToDsl'

let project = ''
const cache = new Map<string, Promise<StoredResult>>()

/** Called when a query result of a project is drawn: the references that follow are about its results. */
export function rememberProject(id: string | undefined): void {
  if (id) project = id
}

function load(result: string): Promise<StoredResult> {
  if (!project) return Promise.reject(new Error('no analysis project is open in this conversation'))
  const key = `${project}/${result}`
  let found = cache.get(key)
  if (!found) {
    found = api.getText(`/analytics/results/${project}/${result}`).then((text) => JSON.parse(text) as StoredResult)
    found.catch(() => cache.delete(key))
    cache.set(key, found)
  }
  return found
}

setDataRefResolver({
  has: hasRefs,
  resolve: async (code) => {
    const names = resultsNamed(code)
    const loaded: Record<string, StoredResult> = {}
    await Promise.all(names.map(async (name) => (loaded[name] = await load(name))))
    return substitute(code, loaded)
  }
})
