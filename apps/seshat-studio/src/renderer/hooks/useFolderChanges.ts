import { useCallback, useEffect, useState } from 'react'
import { api } from '@renderer/api/client'
import type { FolderChanges } from '@renderer/lib/folderChanges'

type Answer = { folder: string; changes: FolderChanges | null; error: string | null }

/**
 * What changed in a folder since its last commit (25.2), read when the folder is first shown, when `revision` changes
 * (a tool of the agent ended), when the window comes back and when asked. `version` changes with each read asked, for
 * what must be read again with it (the tree, the file shown).
 */
export function useFolderChanges(folder: string | undefined, revision: string) {
  const [answer, setAnswer] = useState<Answer | null>(null)
  const [asked, setAsked] = useState(0)
  const refresh = useCallback(() => setAsked((count) => count + 1), [])

  useEffect(() => {
    // A commit made, or a file saved, in another program shows when the person comes back.
    const back = () => {
      if (document.visibilityState === 'visible') refresh()
    }
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', back)
    return () => {
      window.removeEventListener('focus', back)
      document.removeEventListener('visibilitychange', back)
    }
  }, [refresh])

  useEffect(() => {
    if (!folder) return
    let current = true
    api.post<FolderChanges>('/files/changes', { workspace_path: folder })
      .then((changes) => current && setAnswer({ folder, changes, error: null }))
      .catch((error: unknown) => current && setAnswer({ folder, changes: null, error: error instanceof Error ? error.message : String(error) }))
    return () => {
      current = false
    }
  }, [folder, revision, asked])

  // Another folder's answer is not this one's.
  const here = answer && answer.folder === folder ? answer : null
  return { changes: here?.changes ?? null, error: here?.error ?? null, version: `${revision}:${asked}`, refresh }
}
