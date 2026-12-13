import { useUIStore } from '@renderer/stores/ui'

/** How much of a run of steps is open before the reader asks: a line (compact), a line per family once opened (standard), every call (detailed). */
export type StepDetail = 'compact' | 'standard' | 'detailed'

/** The level for a choice: Standard when the person made none, so that nothing opens by itself. */
export function stepDetail(choice: StepDetail | null): StepDetail {
  return choice ?? 'standard'
}

/** The person's level of detail of the steps. */
export function useStepDetail(): StepDetail {
  return stepDetail(useUIStore((state) => state.stepDetailChoice))
}
