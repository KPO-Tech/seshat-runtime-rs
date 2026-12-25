// What Seshat Studio shows. The desktop app is one person on one machine: no account, no organization, and the
// Knowledge platform and the community Store are other products, so they are not in it. The flags stay (a few screens
// ask for them), fixed.
export type Edition = {
  // Which build this is: the general Studio, or Seshat Analytics (phase 32), the same app with a smaller home, its own name and the
  // data-analysis engine and skill put in place at first start. Chosen when the page is built (VITE_SESHAT_EDITION=analytics).
  id: 'studio' | 'analytics'
  // The name of the product, in the title bar and the window.
  name: string
  // What the agents do by themselves: scheduled tasks, teams, workflows. Off in Analytics: one person asking questions of data.
  agentWork: boolean
  // The workflows entry in the rail. Off for now (the page and its code stay): decided with the owner 2026-12-21, to remove later or bring back.
  workflows: boolean
  // The plugins page.
  plugins: boolean
  // Welcome screen with log in / create account. Off: the app opens the host's local session by itself.
  accounts: boolean
  // Pairing with a SeshatCloud (config section, admin page, organization connectors, catalogs and policies).
  cloud: boolean
  // Knowledge bases: the selector of the composer and its panel.
  knowledge: boolean
  // The community store page.
  store: boolean
  // The Knowledge platform page, opened from the Store and the sidebar.
  knowledgeApp: boolean
  // The sources of an answer, folded at its end (the web pages behind a chat answer).
  sources: boolean
  // Images and audio: the Images and Audio settings and the composer's dictation (roadmap 15.6, not in the host yet).
  media: boolean
  // How documents are read (reader engines, OCR): the Documents settings (roadmap 14.10, not in the host yet).
  documents: boolean
  // Where files and caches live (a local folder or S3): the Storage settings (not in the host yet).
  storage: boolean
}

const analytics = import.meta.env.VITE_SESHAT_EDITION === 'analytics'

export const edition: Edition = {
  id: analytics ? 'analytics' : 'studio',
  name: analytics ? 'Seshat Analytics' : 'Seshat Studio',
  agentWork: !analytics,
  workflows: false,
  plugins: !analytics,
  accounts: false,
  cloud: false,
  knowledge: false,
  store: false,
  knowledgeApp: false,
  sources: true,
  media: false,
  documents: false,
  storage: false
}
