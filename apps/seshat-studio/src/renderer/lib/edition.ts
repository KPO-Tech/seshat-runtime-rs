// What Seshat Studio shows. The desktop app is one person on one machine: no account, no organization, and the
// Knowledge platform and the community Store are other products, so they are not in it. The flags stay (a few screens
// ask for them), fixed.
export type Edition = {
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

export const edition: Edition = {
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
