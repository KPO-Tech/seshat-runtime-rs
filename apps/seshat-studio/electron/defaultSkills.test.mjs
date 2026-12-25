import assert from 'node:assert/strict'
import test from 'node:test'
import { ensureDefaultSkills, ensureLlamaCpp, ensureRepo, ensureTitlesModel } from './defaultSkills.mjs'

const wait = async () => {}

/** A fake host: a catalog, what is installed, and a download that ends after `ticks` looks. */
function fakeHost({ catalog = ['ppt-master'], installed = [], waits = [], ticks = 1, taskStatus = 'running' } = {}) {
  const state = { installed: [...installed], waiting: new Set(waits), looks: 0, calls: [] }
  return {
    state,
    get: async (path) => {
      state.calls.push(`GET ${path}`)
      if (path === '/skills/repos') {
        if (state.started && ++state.looks >= ticks && taskStatus === 'running') state.installed.push(state.started)
        return { installed: state.installed.map((name) => ({ name })), catalog: catalog.map((name) => ({ name, url: `https://github.com/x/${name}` })) }
      }
      if (path.startsWith('/tasks/')) return { status: taskStatus }
      const name = path.split('/')[3]
      if (path.endsWith('/plan')) {
        const answer = { needs_environment: state.waiting.has(name) }
        return answer
      }
      throw new Error(path)
    },
    post: async (path, body) => {
      state.calls.push(`POST ${path}`)
      if (path === '/skills/repos') {
        state.started = body.url.split('/').pop()
        return { name: state.started, task: { id: 't1' } }
      }
      if (path.endsWith('/environment')) {
        state.waiting.delete(path.split('/')[3])
        return { task: { id: 't2' } }
      }
      throw new Error(path)
    }
  }
}

test('a missing repository is downloaded, then its environment is made', async () => {
  const api = fakeHost({ waits: ['ppt-master'] })
  assert.equal(await ensureRepo({ api, name: 'ppt-master', wait, every: 1 }), 'ready')
  assert.ok(api.state.calls.includes('POST /skills/repos'))
  assert.ok(api.state.calls.includes('POST /skills/repos/ppt-master/environment'))
  assert.deepEqual(api.state.installed, ['ppt-master'])
})

test('an installed repository with nothing to wait for is left alone', async () => {
  const api = fakeHost({ installed: ['ppt-master'] })
  await ensureRepo({ api, name: 'ppt-master', wait, every: 1 })
  assert.ok(!api.state.calls.some((call) => call.startsWith('POST')))
})

test('an installed repository that waits for its environment gets it', async () => {
  const api = fakeHost({ installed: ['ppt-master'], waits: ['ppt-master'] })
  assert.equal(await ensureRepo({ api, name: 'ppt-master', wait, every: 1 }), 'ready')
  assert.ok(api.state.calls.includes('POST /skills/repos/ppt-master/environment'))
})

test('a repository the app does not offer is skipped', async () => {
  const api = fakeHost({ catalog: [] })
  assert.equal(await ensureRepo({ api, name: 'ppt-master', wait, every: 1 }), 'not offered')
})

test('a failed download ends quietly and is logged', async () => {
  const api = fakeHost({ taskStatus: 'failed' })
  const lines = []
  await ensureDefaultSkills({ api, names: ['ppt-master'], log: (line) => lines.push(line), wait, every: 1 })
  assert.equal(lines[0], 'default skill ppt-master: download failed')
  assert.equal(lines[1], 'default skill ppt-master: download failed')
  assert.match(lines[2], /^local engine llama\.cpp: /)
})

test('a host that does not answer never throws', async () => {
  const lines = []
  const api = { get: async () => { throw new Error('GET /skills/repos: 500') }, post: async () => ({}) }
  await ensureDefaultSkills({ api, names: ['ppt-master'], log: (line) => lines.push(line), wait, every: 1 })
  assert.match(lines[0], /500/)
})

function fakeLlama({ installed = null, finalState = 'done', options = [{ id: 'cpu', recommended: false }, { id: 'vulkan', recommended: true }] } = {}) {
  const calls = []
  let started = false
  return {
    calls,
    get: async (path) => {
      calls.push(`GET ${path}`)
      if (path === '/local/install/plan') return { installed, options }
      if (path === '/local/install') return { state: started ? finalState : null, error: finalState === 'failed' ? 'network' : null }
      throw new Error(path)
    },
    post: async (path, body) => {
      calls.push(`POST ${path} ${body.choice}`)
      started = true
      return {}
    }
  }
}

test('llama.cpp is installed without asking, with the build recommended for the machine', async () => {
  const api = fakeLlama()
  assert.equal(await ensureLlamaCpp({ api, wait, every: 1 }), 'installed (vulkan)')
  assert.ok(api.calls.includes('POST /local/install vulkan'))
})

test('an engine already there is left alone, a failed install is reported', async () => {
  const there = fakeLlama({ installed: 'C:/llama' })
  assert.equal(await ensureLlamaCpp({ api: there, wait, every: 1 }), 'ready')
  assert.ok(!there.calls.some((call) => call.startsWith('POST')))
  assert.equal(await ensureLlamaCpp({ api: fakeLlama({ finalState: 'failed' }), wait, every: 1 }), 'install failed: network')
})

test('a repository that fails once is tried once more', async () => {
  const real = fakeHost({ waits: ['ppt-master'] })
  let failures = 1
  const api = { ...real, get: async (path) => { if (path.endsWith('/plan') && failures-- > 0) throw new Error('GET plan: 400'); return real.get(path) }, post: real.post }
  const lines = []
  await ensureDefaultSkills({ api, names: ['ppt-master'], log: (line) => lines.push(line), wait, every: 1 })
  assert.match(lines[0], /400/)
  assert.equal(lines[1], 'default skill ppt-master: ready')
})

function fakeTitles({ enabled = true, engine = true, downloaded = false, finalState = 'ok' } = {}) {
  const calls = []
  let started = false
  return {
    calls,
    get: async () => ({
      enabled,
      engine_installed: engine,
      model: 'small',
      models: [{ id: 'small', downloaded: downloaded || (started && finalState === 'ok'), download: started && finalState === 'failed' ? { state: 'failed', error: 'network' } : null }]
    }),
    post: async (path) => {
      calls.push(`POST ${path}`)
      started = true
      return {}
    }
  }
}

test('the small titles model is downloaded without asking once its engine is there', async () => {
  const api = fakeTitles()
  assert.equal(await ensureTitlesModel({ api, wait, every: 1 }), 'installed')
  assert.deepEqual(api.calls, ['POST /titles/models/small'])
})

test('titles turned off, no engine, a model already there, a failed download', async () => {
  assert.equal(await ensureTitlesModel({ api: fakeTitles({ enabled: false }), wait, every: 1 }), 'off')
  assert.equal(await ensureTitlesModel({ api: fakeTitles({ engine: false }), wait, every: 1 }), 'no engine')
  const there = fakeTitles({ downloaded: true })
  assert.equal(await ensureTitlesModel({ api: there, wait, every: 1 }), 'ready')
  assert.deepEqual(there.calls, [])
  assert.equal(await ensureTitlesModel({ api: fakeTitles({ finalState: 'failed' }), wait, every: 1 }), 'download failed: network')
})
