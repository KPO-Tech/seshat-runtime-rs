import { useSessionStore } from '@renderer/stores/session'
import { gitFolder } from '@renderer/lib/gitFolder'
import { BranchLabel } from './BranchLabel'
import { ContextGauge } from './ContextGauge'
import { WorkflowPicker } from '../workflow/WorkflowPicker'
import { RunsButton } from '../workflow/RunsButton'

/** The line under the composer: the git branch on the left, how full the context is on the right. */
export function ComposerStatusRow({ sessionId, projectPath }: { sessionId: string; projectPath?: string }) {
  const session = useSessionStore((s) => s.sessions.find((item) => item.id === sessionId))
  const folder = gitFolder({ projectPath: projectPath || session?.projectPath, workspacePath: session?.workspacePath })

  return (
    <div className="mt-1.5 flex min-h-4 items-center justify-between gap-3 px-2">
      <div className="flex min-w-0 items-center gap-2">
        <BranchLabel folder={folder} />
        {/* A run needs a project: its files, its checks, its git (14.20e1). */}
        {(projectPath || session?.projectPath) && <WorkflowPicker sessionId={sessionId} />}
        <RunsButton sessionId={sessionId} />
      </div>
      <ContextGauge sessionId={sessionId} />
    </div>
  )
}
