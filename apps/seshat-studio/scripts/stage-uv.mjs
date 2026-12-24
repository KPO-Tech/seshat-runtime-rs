// Seshat Analytics (phase 32, A7): puts the `uv` program where the installer takes it (uv-bin/), so the app can make the engine's Python
// environment at the first start. uv is MIT / Apache-2.0. It is taken from SESHAT_UV, else the machine's PATH: one build machine, one copy.
import { copyFileSync, existsSync, mkdirSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { findUv } from '../electron/analyticsEnv.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const uv = findUv()
if (!uv) {
  console.error('uv was not found: install it (https://docs.astral.sh/uv/) or set SESHAT_UV to its path.')
  process.exit(1)
}
const target = join(here, '..', 'uv-bin')
mkdirSync(target, { recursive: true })
const name = process.platform === 'win32' ? 'uv.exe' : 'uv'
copyFileSync(uv, join(target, name))
if (!existsSync(join(target, name))) process.exit(1)
console.log(`uv staged: ${uv} -> uv-bin/${name}`)
