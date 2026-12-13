import { api } from '@renderer/api/client'
import { backendToken } from '@renderer/api/backend'
import type { LoginResponse } from '@renderer/api/types'
import { useAuthStore } from '@renderer/stores/auth'

// Seshat Studio has one person on one machine: the session is the host's local one, opened by showing it the token the
// shell gave the page. Accounts, organizations and sign-in belong to the SeshatOS platform, not to this app.
export function useAuth() {
  const store = useAuthStore()

  async function continueWithoutAccount() {
    const proof = backendToken()
    const res = await api.post<LoginResponse>('/auth/local-session', undefined, proof ? { 'X-Seshat-Local-Proof': proof } : undefined)
    store.setSession({ user: res.user, roles: res.roles ?? [], isAuthenticated: true }, res.token)
    return res.user
  }

  // The app opens the local session by itself, so there is nothing to restore: the page is ready to ask.
  async function restoreSession() {
    store.setRestoring(false)
  }

  async function logout() {
    store.logout()
  }

  return {
    user: store.user,
    isAuthenticated: store.isAuthenticated,
    restoring: store.restoring,
    logout,
    continueWithoutAccount,
    restoreSession
  }
}
