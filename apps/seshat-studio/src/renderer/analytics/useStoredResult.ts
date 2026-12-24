import { useEffect, useState } from 'react'
import { api } from '@renderer/api/client'
import type { StoredResult } from './resultToDsl'

/** A stored result of the analytics engine, read from the host (behind the token), with the failure when it cannot be read. */
export function useStoredResult(project: string | undefined, id: string | undefined, version = 0): { data: StoredResult | null; error: string } {
  const [data, setData] = useState<StoredResult | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    if (!id || !project) return
    let live = true
    setData((current) => (current?.id === id ? current : null))
    // A new version of the same result keeps what is shown until it is read.
    setError('')
    api
      .getText(`/analytics/results/${project}/${id}`)
      .then((text) => live && setData(JSON.parse(text) as StoredResult))
      .catch((failure) => live && setError(String(failure?.message ?? failure)))
    return () => {
      live = false
    }
  }, [id, project, version])
  return { data, error }
}
