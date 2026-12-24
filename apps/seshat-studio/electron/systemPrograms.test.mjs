import assert from 'node:assert/strict'
import { join } from 'node:path'
import test from 'node:test'
import { ensureSystemPrograms, findNode } from './systemPrograms.mjs'

const programs = (state) => [
  { name: 'A', winget: 'x.A', find: () => state.a },
  { name: 'B', winget: 'x.B', find: () => state.b }
]

test('what is there is left alone, what is missing is installed with winget, without asking', async () => {
  const state = { a: '/a', b: null }
  const calls = []
  const run = async (program, args) => {
    calls.push([program, ...args])
    state.b = '/b'
    return 0
  }
  const lines = await ensureSystemPrograms({ platform: 'win32', programs: programs(state), run })
  assert.deepEqual(lines, ['system program A: ready', 'system program B: installed'])
  assert.equal(calls.length, 1)
  assert.deepEqual(calls[0].slice(0, 4), ['winget', 'install', '--id', 'x.B'])
  assert.ok(calls[0].includes('--silent') && calls[0].includes('--accept-package-agreements'))
})

test('a failing winget is logged, never thrown, and the next program is still tried', async () => {
  const state = { a: null, b: null }
  const run = async (_p, args) => {
    if (args.includes('x.A')) throw new Error('no winget')
    return 5
  }
  const lines = await ensureSystemPrograms({ platform: 'win32', programs: programs(state), run })
  assert.deepEqual(lines, ['system program A: no winget', 'system program B: failed (5)'])
})

test('other systems only say what is missing', async () => {
  const lines = await ensureSystemPrograms({ platform: 'linux', programs: programs({ a: null, b: '/b' }), run: async () => assert.fail('no install') })
  assert.match(lines[0], /missing/)
  assert.equal(lines[1], 'system program B: ready')
})

test('node is found on the path or in its standard folder', () => {
  assert.equal(findNode({ env: { PATH: 'C:\\x' }, platform: 'win32', exists: (f) => f === join('C:\\x', 'node.exe') }), join('C:\\x', 'node.exe'))
  assert.ok(findNode({ env: { PATH: '', ProgramFiles: 'C:\\PF' }, platform: 'win32', exists: (f) => f === join('C:\\PF', 'nodejs', 'node.exe') }))
  assert.equal(findNode({ env: { PATH: '/a' }, platform: 'linux', exists: () => false }), null)
})
