import { useUIStore } from '@renderer/stores/ui'

/** Whether turns fold behind their "Worked for ..." line when the person made no choice: in the Home chat, not in a project. */
export function condenseByDefault(projectPath: string | undefined): boolean {
  return !projectPath
}

/** Whether the finished turns of a session are condensed: the person's choice, else the default of the place (Home or a project). */
export function useCondenseTurns(projectPath: string | undefined): boolean {
  const choice = useUIStore((state) => state.condenseChoice)
  return choice ?? condenseByDefault(projectPath)
}
