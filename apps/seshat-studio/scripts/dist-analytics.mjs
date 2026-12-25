// Seshat Analytics (phase 32, A4): the page built for the edition, then the installer from electron-builder.analytics.cjs.
//   node scripts/dist-analytics.mjs build   the page only (dist/)
//   node scripts/dist-analytics.mjs pack    the unpacked app (release-analytics/)
//   node scripts/dist-analytics.mjs dist    the installer
// The host program and the sandbox sidecar are staged first, as for Studio (scripts/stage-host.mjs; see `make studio-pack`).
import { spawnSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'

const require = createRequire(import.meta.url)
const mode = process.argv[2] ?? 'dist'
const env = { ...process.env, VITE_SESHAT_EDITION: 'analytics' }

function run(program, args) {
  const done = spawnSync(program, args, { stdio: 'inherit', env })
  if (done.status !== 0) process.exit(done.status ?? 1)
}

run(process.execPath, [join(dirname(require.resolve('vite/package.json')), 'bin', 'vite.js'), 'build'])
if (mode !== 'build') run(process.execPath, [join(import.meta.dirname, 'stage-uv.mjs')])
if (mode !== 'build') {
  const builder = join(dirname(require.resolve('electron-builder/package.json')), 'cli.js')
  run(process.execPath, [builder, '--config', 'electron-builder.analytics.cjs', ...(mode === 'pack' ? ['--dir'] : [])])
}
