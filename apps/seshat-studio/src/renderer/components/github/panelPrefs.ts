// How the person likes the panel, kept on this machine: a panel drawn again (full size, another pull request, the next
// start) is as they left it.
import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import { TREE_WIDTH } from '@renderer/components/files/treeWidth'

/** A diff in one column or in two. */
export type Layout = 'unified' | 'split'

type Prefs = {
  layout: Layout
  setLayout: (layout: Layout) => void
  treeShown: boolean
  showTree: (shown: boolean) => void
  /** None until the person drags it: the tree is then at its narrowest. */
  treeWidth: number | null
  setTreeWidth: (width: number) => void
}

export const usePanelPrefs = create<Prefs>()(
  persist(
    (set) => ({
      layout: 'unified',
      setLayout: (layout) => set({ layout }),
      treeShown: true,
      showTree: (treeShown) => set({ treeShown }),
      treeWidth: null,
      setTreeWidth: (width) => set({ treeWidth: Math.min(TREE_WIDTH.most, Math.max(TREE_WIDTH.least, Math.round(width))) }),
    }),
    // The width kept by the first build was one of a wider panel: forgotten.
    { name: 'seshat.github.panel', version: 1, migrate: (kept) => ({ ...(kept as Prefs), treeWidth: null }) },
  ),
)
