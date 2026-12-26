import { create } from 'zustand'

// Whether the session panel's Results card is open: closed until the person opens it, then open, restarts included, until they close it.
const KEY = 'seshat.sessionPanel.resultsOpen'

function read(): boolean {
  try {
    return localStorage.getItem(KEY) === 'true'
  } catch {
    return false
  }
}

export const useOutputsCard = create<{ open: boolean; setOpen: (open: boolean) => void }>((set) => ({
  open: read(),
  setOpen: (open) => {
    try {
      localStorage.setItem(KEY, String(open))
    } catch {
      // the choice is kept for this visit only
    }
    set({ open })
  },
}))
