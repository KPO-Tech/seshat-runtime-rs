import { Branch, Checklist, Eyes, Lightning, Merge, Terminal, TestTube, Upload } from '@icon-park/react'
import type { StepKind } from '@renderer/components/chat/workflow/runTypes'

/** The icon of a step, by what it does. */
export function StepIcon({ kind, size = 16 }: { kind: StepKind; size?: number }) {
  const props = { theme: 'outline' as const, size }
  switch (kind) {
    case 'plan':
      return <Checklist {...props} />
    case 'build':
      return <Terminal {...props} />
    case 'checks':
      return <TestTube {...props} />
    case 'review':
      return <Eyes {...props} />
    case 'pull_request':
      return <Upload {...props} />
    case 'merge':
      return <Merge {...props} />
  }
}

/** The icon of a workflow, from the name the host gives (`idea`, `bolt`); an unknown name gets the branch. */
export function WorkflowIcon({ name, size = 20 }: { name: string; size?: number }) {
  const props = { theme: 'outline' as const, size }
  return name === 'bolt' ? <Lightning {...props} /> : <Branch {...props} />
}
