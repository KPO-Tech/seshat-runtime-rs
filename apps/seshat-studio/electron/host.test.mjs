// Run with `npm run test:shell`.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { stop } from './host.mjs'

/** A program standing for the host: it says when it is ready, then does `script`. It never outlives a failed test by long. */
async function started(script, ...args) {
  const first = "process.stdout.write('ready'); setTimeout(() => process.exit(9), 60_000).unref();"
  const child = spawn(process.execPath, ['-e', `${first} ${script}`, ...args], { stdio: ['pipe', 'pipe', 'inherit'] })
  await new Promise((done) => child.stdout.once('data', done))
  return child
}

test('stopping waits for a program that takes its time once its input is closed', { timeout: 40_000 }, async () => {
  const folder = mkdtempSync(join(tmpdir(), 'seshat-host-test-'))
  const mark = join(folder, 'mark')
  try {
    const slow = "process.stdin.resume(); process.stdin.on('end', () => setTimeout(() => { require('node:fs').writeFileSync(process.argv[1], 'done'); process.exit(0) }, 400))"
    const child = await started(slow, mark)
    await stop(child, 20_000)
    assert.equal(existsSync(mark), true)
    assert.equal(child.exitCode, 0)
    // Once it has ended, there is nothing to wait for.
    await stop(child, 20_000)
  } finally {
    rmSync(folder, { recursive: true, force: true })
  }
})

test('a program that goes on is killed once its time is up', { timeout: 20_000 }, async () => {
  const child = await started('process.stdin.resume(); setInterval(() => {}, 1000)')
  const ended = new Promise((done) => child.once('exit', done))
  const begun = Date.now()
  await stop(child, 500)
  const took = Date.now() - begun
  assert.ok(took >= 450 && took < 10_000, `${took} ms`)
  await ended
  assert.ok(child.exitCode !== null || child.signalCode !== null)
})
