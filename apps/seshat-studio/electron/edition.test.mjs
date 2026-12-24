import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { ANALYTICS_SERVER_ID, editionId, enginePython, productName, repointEngine, seedAnalytics } from './edition.mjs'

const temp = () => mkdtempSync(join(tmpdir(), 'edition-'))
function engine() {
  const dir = temp()
  mkdirSync(join(dir, 'skills', 'analyste-donnees'), { recursive: true })
  writeFileSync(join(dir, 'skills', 'analyste-donnees', 'SKILL.md'), '---\nname: analyste-donnees\n---\n')
  return dir
}

test('the edition comes from the environment, else the installer, and defaults to Studio', () => {
  assert.equal(editionId({ env: {}, packageJson: {} }), 'studio')
  assert.equal(editionId({ env: {}, packageJson: { seshatEdition: 'analytics' } }), 'analytics')
  assert.equal(editionId({ env: { SESHAT_EDITION: 'analytics' }, packageJson: {} }), 'analytics')
  assert.equal(editionId({ env: { SESHAT_EDITION: 'nonsense' }, packageJson: {} }), 'studio')
  assert.equal(productName('analytics'), 'Seshat Analytics')
})

test('the first start adds the engine and the skill, and keeps the rest of the settings', () => {
  const dataDir = temp()
  writeFileSync(join(dataDir, 'settings.json'), JSON.stringify({ values: { default_model: 'x', mcp_servers: [{ id: 'other' }] }, extra: 1 }))
  const done = seedAnalytics({ dataDir, engineDir: engine(), python: 'py' })
  assert.deepEqual(done, { server: true, skill: true })
  const settings = JSON.parse(readFileSync(join(dataDir, 'settings.json'), 'utf8'))
  assert.equal(settings.extra, 1)
  assert.equal(settings.values.default_model, 'x')
  assert.deepEqual(settings.values.mcp_servers.map((entry) => entry.id), ['other', ANALYTICS_SERVER_ID])
  const { command, args } = settings.values.mcp_servers[1].transport
  assert.equal(command, 'py')
  assert.ok(args.includes('--home') && args.includes('--privacy') && !JSON.stringify(settings).includes('KEY'))
  assert.ok(existsSync(join(dataDir, 'skills', 'analyste-donnees', 'SKILL.md')))
})

test('a second start changes nothing: a server the person removed stays removed', () => {
  const dataDir = temp()
  const dir = engine()
  seedAnalytics({ dataDir, engineDir: dir, python: 'py' })
  writeFileSync(join(dataDir, 'settings.json'), JSON.stringify({ values: { mcp_servers: [] } }))
  assert.deepEqual(seedAnalytics({ dataDir, engineDir: dir, python: 'py' }), { server: false, skill: false })
  assert.deepEqual(JSON.parse(readFileSync(join(dataDir, 'settings.json'), 'utf8')).values.mcp_servers, [])
})

test('an engine already declared is not declared twice, and a missing skill folder is no failure', () => {
  const dataDir = temp()
  writeFileSync(join(dataDir, 'settings.json'), JSON.stringify({ values: { mcp_servers: [{ id: ANALYTICS_SERVER_ID, custom: true }] } }))
  assert.deepEqual(seedAnalytics({ dataDir, engineDir: temp(), python: 'py' }), { server: false, skill: false })
  assert.equal(JSON.parse(readFileSync(join(dataDir, 'settings.json'), 'utf8')).values.mcp_servers.length, 1)
})

test('the engine runs on the named program, else on the environment the edition prepares, never the system one', () => {
  const dataDir = temp()
  assert.equal(enginePython({ env: { SESHAT_ANALYTICS_PYTHON: 'mine' }, dataDir }), 'mine')
  assert.equal(enginePython({ env: {}, dataDir, platform: 'win32' }), join(dataDir, 'analytics-env', 'Scripts', 'python.exe'))
  assert.equal(enginePython({ env: {}, dataDir, platform: 'linux' }), join(dataDir, 'analytics-env', 'bin', 'python'))
})

test('the engine hands the model the rows by default (Studio) and only the shape in the demonstration edition', () => {
  const privacyOf = (privacy) => {
    const dataDir = temp()
    seedAnalytics({ dataDir, engineDir: engine(), python: 'py', ...(privacy ? { privacy } : {}) })
    const { args } = JSON.parse(readFileSync(join(dataDir, 'settings.json'), 'utf8')).values.mcp_servers[0].transport
    return args[args.indexOf('--privacy') + 1]
  }
  assert.equal(privacyOf(), 'rows')
  assert.equal(privacyOf('shape'), 'shape')
})

test('a file seeded by the first version loses the skill and, in Studio, moves from shape to rows; the edition keeps shape', () => {
  const setup = () => {
    const dataDir = temp()
    const dir = engine()
    seedAnalytics({ dataDir, engineDir: dir, python: 'py', privacy: 'shape' })
    writeFileSync(join(dataDir, 'edition-analytics.json'), JSON.stringify({ seed: 1 }))
    mkdirSync(join(dataDir, 'skills', 'analyste-donnees'), { recursive: true })
    writeFileSync(join(dataDir, 'skills', 'analyste-donnees', 'SKILL.md'), 'old')
    return { dataDir, dir }
  }
  const privacyIn = (dataDir) => {
    const { args } = JSON.parse(readFileSync(join(dataDir, 'settings.json'), 'utf8')).values.mcp_servers[0].transport
    return args[args.indexOf('--privacy') + 1]
  }
  const studio = setup()
  // The engine of this version ships no skill (its folder is gone): a fresh, empty engine folder stands for it.
  seedAnalytics({ dataDir: studio.dataDir, engineDir: temp(), python: 'py', privacy: 'rows' })
  assert.equal(privacyIn(studio.dataDir), 'rows')
  assert.equal(existsSync(join(studio.dataDir, 'skills', 'analyste-donnees')), false)
  assert.equal(JSON.parse(readFileSync(join(studio.dataDir, 'edition-analytics.json'), 'utf8')).seed, 2)
  const edition = setup()
  seedAnalytics({ dataDir: edition.dataDir, engineDir: temp(), python: 'py', privacy: 'shape' })
  assert.equal(privacyIn(edition.dataDir), 'shape')
})

test('the engine of the settings follows the build: moved when it is ours and elsewhere, left when the person chose it', () => {
  const place = (name) => {
    const dir = join(temp(), name)
    mkdirSync(dir, { recursive: true })
    writeFileSync(join(dir, 'serve.py'), '')
    return dir
  }
  const scriptIn = (dataDir) => JSON.parse(readFileSync(join(dataDir, 'settings.json'), 'utf8')).values.mcp_servers[0].transport.args[0]
  const old = place('analytics-engine')
  const now = place('analytics-engine')
  const dataDir = temp()
  seedAnalytics({ dataDir, engineDir: old, python: 'py' })
  assert.equal(scriptIn(dataDir), join(old, 'serve.py'))
  assert.equal(repointEngine({ dataDir, engineDir: now }), true)
  assert.equal(scriptIn(dataDir), join(now, 'serve.py'))
  assert.equal(repointEngine({ dataDir, engineDir: now }), false, 'already there: nothing written')
  const mine = place('my-own-engine')
  const other = temp()
  seedAnalytics({ dataDir: other, engineDir: mine, python: 'py' })
  assert.equal(repointEngine({ dataDir: other, engineDir: now }), false, 'a script the person put elsewhere is left alone')
  assert.equal(scriptIn(other), join(mine, 'serve.py'))
  assert.equal(repointEngine({ dataDir: temp(), engineDir: now }), false, 'no settings: nothing to move')
})

test('the engine lists the three tools that run without asking, and a folder seeded before gets the list once', () => {
  const dir = join(temp(), 'analytics-engine')
  mkdirSync(dir, { recursive: true })
  writeFileSync(join(dir, 'serve.py'), '')
  const dataDir = temp()
  const file = join(dataDir, 'settings.json')
  const server = () => JSON.parse(readFileSync(file, 'utf8')).values.mcp_servers[0]
  seedAnalytics({ dataDir, engineDir: dir, python: 'py' })
  assert.deepEqual(server().allowed_tools, ['remember', 'dashboard', 'create_report'])
  const settings = JSON.parse(readFileSync(file, 'utf8'))
  delete settings.values.mcp_servers[0].allowed_tools
  writeFileSync(file, JSON.stringify(settings))
  assert.equal(repointEngine({ dataDir, engineDir: dir }), true)
  assert.deepEqual(server().allowed_tools, ['remember', 'dashboard', 'create_report'])
  assert.equal(repointEngine({ dataDir, engineDir: dir }), false)
})
