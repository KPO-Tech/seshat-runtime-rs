// The installer of Seshat Analytics (phase 32, A4): the same app as Seshat Studio under its own name, identifier and data folder, with
// the data-analysis engine in its resources. Build it with `npm run dist:analytics` (the page is built with VITE_SESHAT_EDITION=analytics).
const base = require('./package.json').build

module.exports = {
  ...base,
  appId: 'dev.seshat.analytics',
  productName: 'Seshat Analytics',
  // Its own name for Electron, so its data folder is not Studio's, and the edition the shell reads.
  extraMetadata: { name: 'seshat-analytics', seshatEdition: 'analytics' },
  directories: { ...base.directories, output: 'release-analytics' },
  // The engine and `uv` are in Studio's own resources now (phase 33, 33.2c): nothing more to add.
  nsis: { ...base.nsis, shortcutName: 'Seshat Analytics' }
}
