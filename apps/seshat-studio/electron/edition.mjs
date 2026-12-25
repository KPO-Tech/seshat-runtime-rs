// The editions of the app (phase 32, A4). Seshat Analytics is Seshat Studio built with `seshatEdition: "analytics"` (the installer's
// package.json says so; SESHAT_EDITION names it in development): its own name, and at the first start the data-analysis engine
// and the analyst skill are put where the host finds them. Everything here is plain files, so it is tested without a window.
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'

export const ANALYTICS_SERVER_ID = 'analytics'
// The engine's tools that write only in the project's own analysis and report folders: a walk through an analysis is not stopped for them
// (33.9b). Commands, other files and marking a column sensitive still ask.
const UNASKED_TOOLS = ['remember', 'dashboard', 'create_report']
export const SKILL_NAME = 'analyste-donnees'
/** Bump it when the skill's text changes: the copy in the data folder is renewed once. */
const SEED_VERSION = 2

/** The edition: the environment first (development), else what the installer's package.json says. */
export function editionId({ env = process.env, packageJson = {} } = {}) {
  const named = env.SESHAT_EDITION || packageJson.seshatEdition
  return named === 'analytics' ? 'analytics' : 'studio'
}

export function productName(id) {
  return id === 'analytics' ? 'Seshat Analytics' : 'Seshat Studio'
}

/**
 * The program that runs the engine: named, else the environment the edition prepares in the data folder (analyticsEnv.mjs makes it at the
 * first start, in the background, and asks the host to reload its servers when it is ready). Always that path, so the settings written at
 * the first start stay right once it exists; never the system's Python, whose packages are no one's to count on.
 */
export function enginePython({ env = process.env, dataDir, platform = process.platform } = {}) {
  if (env.SESHAT_ANALYTICS_PYTHON) return env.SESHAT_ANALYTICS_PYTHON
  return platform === 'win32' ? join(dataDir, 'analytics-env', 'Scripts', 'python.exe') : join(dataDir, 'analytics-env', 'bin', 'python')
}

/** The entry of the host's MCP settings that starts the engine: arguments only, no secret, no path to a package. */
export function engineServer({ python, engineDir, dataDir, privacy = 'shape' }) {
  return {
    id: ANALYTICS_SERVER_ID,
    display_name: 'Analyse de données',
    enabled: true,
    secret_names: [],
    timeout_secs: 120,
    transport: { type: 'stdio', command: python, args: [join(engineDir, 'serve.py'), '--home', join(dataDir, 'analytics'), '--privacy', privacy] },
    allowed_tools: [...UNASKED_TOOLS]
  }
}

function readSettings(file) {
  try {
    return JSON.parse(readFileSync(file, 'utf8'))
  } catch {
    return {}
  }
}

/**
 * Every start: the `analytics` server of the settings points at the engine of THIS build. A data folder is seeded once, with the path of the
 * build that seeded it; a later build (another install folder, a rebuilt app) would go on running the old engine, with its old tools. Only an
 * entry of our own layout is moved (its script is `serve.py` of an `analytics-engine` folder, its Python is a file of the environment);
 * one the person pointed elsewhere is left alone. Returns whether the settings changed.
 */
export function repointEngine({ dataDir, engineDir }) {
  const file = join(dataDir, 'settings.json')
  const settings = readSettings(file)
  const values = settings.values && typeof settings.values === 'object' ? settings.values : {}
  const entry = Array.isArray(values.mcp_servers) ? values.mcp_servers.find((candidate) => candidate?.id === ANALYTICS_SERVER_ID) : undefined
  const args = entry?.transport?.args
  if (!Array.isArray(args) || typeof args[0] !== 'string') return false
  const current = args[0]
  const wanted = join(engineDir, 'serve.py')
  const ours = basename(current) === 'serve.py' && basename(dirname(current)) === 'analytics-engine'
  if (!ours) return false
  const moved = current !== wanted && existsSync(wanted)
  // A folder seeded before 33.9b gets the list; one that has a list keeps it.
  const unlisted = entry.allowed_tools === undefined
  if (!moved && !unlisted) return false
  if (moved) args[0] = wanted
  if (unlisted) entry.allowed_tools = [...UNASKED_TOOLS]
  writeFileSync(file, JSON.stringify(settings, null, 1))
  return true
}

/**
 * Puts the engine and the skill in place, once (for Studio itself since phase 33, 33.2c, as for the Analytics edition). `privacy` is what the
 * engine hands the model of a result: `rows` (the model sees the data, the default of the product), `shape` (the demonstration's edition).
 * The settings gain the `analytics` server unless the person has one (or removed it: the
 * marker says it was offered), and the skill folder is copied into the host's `skills` folder. Nothing else of the settings is touched.
 * Returns what it did, for the log.
 */
export function seedAnalytics({ dataDir, engineDir, python = enginePython({ dataDir }), privacy = 'rows' }) {
  const marker = join(dataDir, 'edition-analytics.json')
  const seeded = readSettings(marker).seed ?? 0
  if (seeded >= SEED_VERSION) return { server: false, skill: false }
  mkdirSync(dataDir, { recursive: true })
  const file = join(dataDir, 'settings.json')
  const settings = readSettings(file)
  const values = settings.values && typeof settings.values === 'object' ? settings.values : {}
  const servers = Array.isArray(values.mcp_servers) ? values.mcp_servers : []
  let server = false
  if (seeded === 0 && !servers.some((entry) => entry?.id === ANALYTICS_SERVER_ID)) {
    servers.push(engineServer({ python, engineDir, dataDir, privacy }))
    writeFileSync(file, JSON.stringify({ ...settings, values: { ...values, mcp_servers: servers } }, null, 1))
    server = true
  } else if (seeded === 1) {
    // Version 2 (phase 33, 33.2b): the analyst's own prompt replaces the skill, and Studio's engine gives the model the rows. A file seeded
    // by the first version is moved over once: the skill copy is removed, and `shape` becomes `rows` where the engine was ours (not the edition's).
    rmSync(join(dataDir, 'skills', SKILL_NAME), { recursive: true, force: true })
    const entry = servers.find((candidate) => candidate?.id === ANALYTICS_SERVER_ID)
    const args = entry?.transport?.args
    const at = Array.isArray(args) ? args.indexOf('--privacy') : -1
    if (privacy === 'rows' && at >= 0 && args[at + 1] === 'shape') {
      args[at + 1] = 'rows'
      writeFileSync(file, JSON.stringify({ ...settings, values: { ...values, mcp_servers: servers } }, null, 1))
      server = true
    }
  }
  const from = join(engineDir, 'skills', SKILL_NAME)
  let skill = false
  if (existsSync(from)) {
    cpSync(from, join(dataDir, 'skills', SKILL_NAME), { recursive: true })
    skill = true
  }
  writeFileSync(marker, JSON.stringify({ seed: SEED_VERSION }))
  return { server, skill }
}
