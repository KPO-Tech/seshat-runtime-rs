import type { ComponentType } from 'react'
import { architectureComponents } from './components/architecture'
import { chartComponents } from './components/charts'
import { dataComponents } from './components/data'
import { formComponents } from './components/forms'
import { guidanceComponents } from './components/guidance'
import { interactionComponents } from './components/interaction'
import { designComponents } from './components/design'
import { diagramComponents } from './components/diagrams'
import { quizComponents } from './components/quiz'
import { sheetComponents } from './components/sheet'
import { varsComponents } from './components/vars'
import { layoutComponents } from './components/layout'
import { plotComponents } from './components/plot'
import { statsComponents } from './components/stats'
import { statChartComponents } from './components/statcharts'
import { textComponents } from './components/text'
import type { ComponentProps } from './NodeView'

export const REGISTRY: Record<string, ComponentType<ComponentProps>> = {
  ...layoutComponents,
  ...textComponents,
  ...dataComponents,
  ...guidanceComponents,
  ...architectureComponents,
  ...chartComponents,
  ...plotComponents,
  ...statsComponents,
  ...statChartComponents,
  ...interactionComponents,
  ...varsComponents,
  ...quizComponents,
  ...sheetComponents,
  ...designComponents,
  ...diagramComponents,
  ...formComponents
}

export const DRAWN_COMPONENTS: readonly string[] = Object.keys(REGISTRY)
