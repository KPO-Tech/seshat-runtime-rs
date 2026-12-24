import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { dependenciesFingerprint, ensureAnalyticsEnv, envPython, findUv } from './analyticsEnv.mjs'

const temp = () => mkdtempSync(join(tmpdir(), 'aenv-'))
function engine(text = '[project]\ndependencies = ["duckdb"]\n') {
  const dir = temp()
  writeFileSync(join(dir, 'pyproject.toml'), text)
  return dir
}
/** A fake uv: `venv` makes the interpreter file, `pip install` succeeds. */
const fakeUv = (calls, fail = null) => async (_program, args) => {
  calls.push(args.slice(0, 2).join(' '))
  if (args[0] === fail) return 1
  if (args[0] === 'venv') {
    const folder = args.at(-1)
    mkdirSync(join(folder, process.platform === 'win32' ? 'Scripts' : 'bin'), { recursive: true })
    writeFileSync(envPython(join(folder, '..')), '')
  }
  return 0
}

test('the environment is made once, then found ready', async () => {
  const dataDir = temp()
  const engineDir = engine()
  const calls = []
  assert.equal(await ensureAnalyticsEnv({ dataDir, engineDir, uv: 'uv', run: fakeUv(calls) }), 'made')
  assert.deepEqual(calls, ['venv --python', 'pip install'])
  assert.equal(await ensureAnalyticsEnv({ dataDir, engineDir, uv: null, run: fakeUv(calls) }), 'ready')
  assert.equal(calls.length, 2)
})

test('new packages in the engine renew the environment', async () => {
  const dataDir = temp()
  const engineDir = engine()
  const calls = []
  await ensureAnalyticsEnv({ dataDir, engineDir, uv: 'uv', run: fakeUv(calls) })
  writeFileSync(join(engineDir, 'pyproject.toml'), '[project]\ndependencies = ["duckdb", "pandas"]\n')
  assert.equal(await ensureAnalyticsEnv({ dataDir, engineDir, uv: 'uv', run: fakeUv(calls) }), 'made')
  assert.equal(calls.length, 4)
})

test('a missing uv or a failing step is a quiet failure, and a half-made environment is not taken for ready', async () => {
  const dataDir = temp()
  const engineDir = engine()
  assert.equal(await ensureAnalyticsEnv({ dataDir, engineDir, uv: null }), 'failed:no-uv')
  assert.equal(await ensureAnalyticsEnv({ dataDir, engineDir, uv: 'uv', run: fakeUv([], 'pip') }), 'failed:install')
  assert.equal(existsSync(join(dataDir, 'analytics-env', 'seshat-ready.json')), false)
  assert.equal(await ensureAnalyticsEnv({ dataDir, engineDir, uv: 'uv', run: fakeUv([], 'venv') }), 'failed:venv')
})

test('uv is looked for as named, in the app, then on the path', () => {
  assert.equal(findUv({ env: { SESHAT_UV: '/x/uv' }, exists: () => true }), '/x/uv')
  assert.equal(findUv({ env: { SESHAT_UV: '/x/uv' }, exists: () => false }), null)
  assert.equal(findUv({ env: { PATH: '/a:/b' }, resourcesPath: '/res', platform: 'linux', exists: (p) => p === join('/res', 'uv', 'uv') }), join('/res', 'uv', 'uv'))
  assert.equal(findUv({ env: { PATH: '/a:/b' }, platform: 'linux', exists: (p) => p === join('/b', 'uv') }), join('/b', 'uv'))
  assert.equal(findUv({ env: { PATH: '/a' }, platform: 'linux', exists: () => false }), null)
})

test('the fingerprint follows the engine\'s pyproject', () => {
  assert.notEqual(dependenciesFingerprint(engine('a')), dependenciesFingerprint(engine('b')))
  assert.equal(dependenciesFingerprint(temp()), 'none')
})
