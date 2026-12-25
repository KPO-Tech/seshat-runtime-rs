// The Python environment of the analysis engine (phase 32, A7): one folder in the data folder, made by `uv` (shipped with the app) at the first
// start, in the background. uv fetches a Python of its own if the machine has none and installs the engine's packages from its pyproject; it
// needs the network that once, then the engine runs offline. A marker records which packages were installed, so a new engine version that
// asks for others renews the environment. Nothing here touches the system's Python.
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, readFileSync } from 'node:fs'
import { mkdir, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

const PYTHON_VERSION = '3.12'
const STEP_LIMIT_MS = 30 * 60_000

export function envDir(dataDir) {
  return join(dataDir, 'analytics-env')
}

export function envPython(dataDir, platform = process.platform) {
  return platform === 'win32' ? join(envDir(dataDir), 'Scripts', 'python.exe') : join(envDir(dataDir), 'bin', 'python')
}

/** The `uv` program: named, else the one shipped in the app's resources, else the system's (development). Null when none is found. */
export function findUv({ env = process.env, resourcesPath, platform = process.platform, exists = existsSync } = {}) {
  if (env.SESHAT_UV) return exists(env.SESHAT_UV) ? env.SESHAT_UV : null
  const name = platform === 'win32' ? 'uv.exe' : 'uv'
  if (resourcesPath && exists(join(resourcesPath, 'uv', name))) return join(resourcesPath, 'uv', name)
  const searched = (env.PATH ?? env.Path ?? '').split(platform === 'win32' ? ';' : ':').filter(Boolean)
  for (const folder of searched) if (exists(join(folder, name))) return join(folder, name)
  return null
}

/** What the engine asks for: the text of its pyproject's dependencies, so the marker changes when they do. */
export function dependenciesFingerprint(engineDir) {
  try {
    return createHash('sha256').update(readFileSync(join(engineDir, 'pyproject.toml'))).digest('hex').slice(0, 16)
  } catch {
    return 'none'
  }
}

function runProgram(program, args, limit = STEP_LIMIT_MS) {
  return new Promise((done) => {
    const child = spawn(program, args, { stdio: 'ignore', windowsHide: true })
    const timer = setTimeout(() => {
      child.kill()
      done(-1)
    }, limit)
    child.once('error', () => {
      clearTimeout(timer)
      done(-1)
    })
    child.once('exit', (code) => {
      clearTimeout(timer)
      done(code ?? -1)
    })
  })
}

/**
 * Makes the environment when it is missing or out of date. Resolves with `ready` (already fine), `made` (just made: the host must reload
 * its servers), or `failed:<why>` (no uv, no network...; tried again at the next start). Never throws.
 */
export async function ensureAnalyticsEnv({ dataDir, engineDir, uv = findUv(), run = runProgram, log = () => {}, platform = process.platform }) {
  const python = envPython(dataDir, platform)
  const marker = join(envDir(dataDir), 'seshat-ready.json')
  const wanted = dependenciesFingerprint(engineDir)
  try {
    if (existsSync(python) && existsSync(marker) && JSON.parse(readFileSync(marker, 'utf8')).fingerprint === wanted) return 'ready'
  } catch {
    // a marker that cannot be read counts as none
  }
  if (!uv) return 'failed:no-uv'
  try {
    await rm(envDir(dataDir), { recursive: true, force: true })
    await mkdir(dataDir, { recursive: true })
    log('analysis engine: making its Python environment')
    if ((await run(uv, ['venv', '--python', PYTHON_VERSION, envDir(dataDir)])) !== 0) return 'failed:venv'
    if ((await run(uv, ['pip', 'install', '--python', python, '-r', join(engineDir, 'pyproject.toml')])) !== 0) return 'failed:install'
    await writeFile(marker, JSON.stringify({ fingerprint: wanted, python: PYTHON_VERSION }))
    return 'made'
  } catch (error) {
    return `failed:${error?.message ?? error}`
  }
}
