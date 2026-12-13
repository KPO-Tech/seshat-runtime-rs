// How the person likes the Files panel, kept on this machine.
import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import { TREE_WIDTH } from '@renderer/components/files/treeWidth'

type Prefs = {
  treeShown: boolean
  showTree: (shown: boolean) => void
  /** None until the person drags it: the tree is then at its narrowest. */
  treeWidth: number | null
  setTreeWidth: (width: number) => void
  /** Long lines carried to the next one. */
  wrap: boolean
  setWrap: (wrap: boolean) => void
}

export const useFilesPrefs = create<Prefs>()(
  persist(
    (set) => ({
      treeShown: true,
      showTree: (treeShown) => set({ treeShown }),
      treeWidth: null,
      wrap: false,
      setWrap: (wrap) => set({ wrap }),
      setTreeWidth: (width) => set({ treeWidth: Math.min(TREE_WIDTH.most, Math.max(TREE_WIDTH.least, Math.round(width))) }),
    }),
    { name: 'seshat.files.panel', version: 1 },
  ),
)
