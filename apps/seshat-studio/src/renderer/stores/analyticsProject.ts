import { create } from 'zustand'
import { CHOSEN_PROJECT_KEY } from '@renderer/lib/analyticsHome'

/** The project Analytics is working in: chosen on its home, followed by the panel of analyses beside it, remembered between visits. */

function readChosen(): string | null {
  try {
    return window.localStorage.getItem(CHOSEN_PROJECT_KEY)
  } catch {
    return null
  }
}

export const useAnalyticsProject = create<{ id: string | null; choose: (id: string) => void }>((set) => ({
  id: readChosen(),
  choose: (id) => {
    try {
      window.localStorage.setItem(CHOSEN_PROJECT_KEY, id)
    } catch {
      // the choice is only not remembered
    }
    set({ id })
  }
}))
