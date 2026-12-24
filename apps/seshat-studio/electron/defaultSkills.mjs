// Skills every person needs (phase 32, A6): the app brings them by itself, in the background, at the start. A repository of the app's own
// list that is not installed yet is downloaded, then its environment is made (Python packages, Node packages) without asking: the person
// installed the app to have them. A failure (no network, GitHub slow) is logged and tried again at the next start, never shown as an error.
import { setTimeout as sleep } from 'node:timers/promises'

/** Repositories of the app's list (skill_catalog.rs) that are put in place at every start when missing. */
export const DEFAULT_REPOS = ['ppt-master', 'anthropic-skills']

const DOWNLOAD_LIMIT_MS = 15 * 60_000
const ENVIRONMENT_LIMIT_MS = 30 * 60_000

async function until(check, { limit, every, wait }) {
  for (let spent = 0; spent <= limit; spent += every) {
    const value = await check()
    if (value) return value
    await wait(every)
  }
  return null
}

/** One repository: download if missing, then make its environment if it waits for one. Returns what happened, for the log. */
export async function ensureRepo({ api, name, wait = (ms) => sleep(ms), every = 3000, downloadLimit = DOWNLOAD_LIMIT_MS, environmentLimit = ENVIRONMENT_LIMIT_MS }) {
  const listing = await api.get('/skills/repos')
  const offered = listing.catalog.find((entry) => entry.name === name)
  if (!offered) return 'not offered'
  let installed = listing.installed.some((repo) => repo.name === name)
  if (!installed) {
    const started = await api.post('/skills/repos', { url: offered.url })
    const taskId = started.task?.id
    const done = await until(
      async () => {
        const now = await api.get('/skills/repos')
        if (now.installed.some((repo) => repo.name === name)) return 'installed'
        if (taskId) {
          const task = await api.get(`/tasks/${taskId}`)
          if (['failed', 'cancelled', 'interrupted'].includes(task.status)) return `download ${task.status}`
        }
        return null
      },
      { limit: downloadLimit, every, wait }
    )
    if (done !== 'installed') return done ?? 'download too slow'
    installed = true
  }
  const plan = await api.get(`/skills/repos/${encodeURIComponent(name)}/plan`)
  if (!plan.needs_environment) return installed ? 'ready' : 'present'
  await api.post(`/skills/repos/${encodeURIComponent(name)}/environment`, {})
  const made = await until(
    async () => ((await api.get(`/skills/repos/${encodeURIComponent(name)}/plan`)).needs_environment ? null : 'ready'),
    { limit: environmentLimit, every, wait }
  )
  return made ?? 'environment too slow'
}

/**
 * The local model engine (llama.cpp): when the host finds none, installs the build that suits this machine (the plan's recommended one),
 * without asking, and waits for it. Models stay the person's choice (they are large); the engine is what any local model needs.
 */
export async function ensureLlamaCpp({ api, wait = (ms) => sleep(ms), every = 3000, limit = DOWNLOAD_LIMIT_MS }) {
  const plan = await api.get('/local/install/plan')
  if (plan.installed) return 'ready'
  const option = plan.options.find((entry) => entry.recommended) ?? plan.options[0]
  if (!option) return 'no build for this machine'
  const current = await api.get('/local/install')
  if (current.state !== 'running') await api.post('/local/install', { choice: option.id })
  const ended = await until(
    async () => {
      const status = await api.get('/local/install')
      return status.state && status.state !== 'running' ? status : null
    },
    { limit, every, wait }
  )
  if (!ended) return 'install too slow'
  return ended.state === 'done' ? `installed (${option.id})` : `install ${ended.state}: ${ended.error ?? ''}`.trim()
}

/**
 * The small model that makes sharper conversation titles (about 250 MB, on the processor; nothing leaves the machine): downloaded without
 * asking once its engine (llama.cpp) is there, unless the person turned titles off. Needs the engine, so it runs after ensureLlamaCpp.
 */
export async function ensureTitlesModel({ api, wait = (ms) => sleep(ms), every = 3000, limit = DOWNLOAD_LIMIT_MS }) {
  const status = await api.get('/titles')
  if (!status.enabled) return 'off'
  if (!status.engine_installed) return 'no engine'
  const model = status.models.find((entry) => entry.id === status.model)
  if (!model) return 'no model'
  if (model.downloaded) return 'ready'
  if (!model.download || model.download.state !== 'running') await api.post(`/titles/models/${encodeURIComponent(model.id)}`, {})
  const ended = await until(
    async () => {
      const now = (await api.get('/titles')).models.find((entry) => entry.id === model.id)
      if (now?.downloaded) return 'installed'
      if (now?.download && ['failed', 'cancelled'].includes(now.download.state)) return `download ${now.download.state}: ${now.download.error ?? ''}`.trim()
      return null
    },
    { limit, every, wait }
  )
  return ended ?? 'download too slow'
}

/** All the defaults, one after the other (one download at a time keeps a slow line usable). Never throws. */
export async function ensureDefaultSkills({ api, names = DEFAULT_REPOS, log = () => {}, ...options }) {
  for (const name of names) {
    // One more try right away when it did not end well: a failure seen once at a first start (the repository's plan answered 400 after
    // its download) was gone at the next try.
    for (let attempt = 1; attempt <= 2; attempt += 1) {
      let result
      try {
        result = await ensureRepo({ api, name, ...options })
      } catch (error) {
        result = error?.message ?? String(error)
      }
      log(`default skill ${name}: ${result}`)
      if (['ready', 'present', 'not offered'].includes(result)) break
    }
  }
  try {
    log(`local engine llama.cpp: ${await ensureLlamaCpp({ api, ...options })}`)
  } catch (error) {
    log(`local engine llama.cpp: ${error?.message ?? error}`)
  }
  try {
    log(`titles model: ${await ensureTitlesModel({ api, ...options })}`)
  } catch (error) {
    log(`titles model: ${error?.message ?? error}`)
  }
}

/** A small client of the host's API, with the token. */
export function hostApi({ origin, token, fetchImpl = fetch }) {
  const call = async (method, path, body) => {
    const response = await fetchImpl(`${origin}/api/v1${path}`, {
      method,
      headers: { Authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
      body: body === undefined ? undefined : JSON.stringify(body)
    })
    if (!response.ok) throw new Error(`${method} ${path}: ${response.status}`)
    return response.json()
  }
  return { get: (path) => call('GET', path), post: (path, body) => call('POST', path, body) }
}
