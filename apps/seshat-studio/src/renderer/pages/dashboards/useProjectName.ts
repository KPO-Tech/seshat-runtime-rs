import { useEffect } from 'react'
import { normalizeProjectPath } from '@renderer/lib/projects'
import { useProjectsStore } from '@renderer/stores/projects'

const key = (folder: string) => normalizeProjectPath(folder).toLowerCase()

/** The project's name, else the folder's last part. */
export function useProjectName() {
  const projects = useProjectsStore((state) => state.projects)
  useEffect(() => {
    void useProjectsStore.getState().load().catch(() => undefined)
  }, [])
  return (folder: string) => {
    const name = projects.find((project) => key(project.path) === key(folder))?.name || folder
    // A folder added without a name of its own carries its whole path: only its last part is read here.
    return /[\\/]/.test(name) ? (normalizeProjectPath(name).split(/[\\/]+/).filter(Boolean).pop() ?? name) : name
  }
}
