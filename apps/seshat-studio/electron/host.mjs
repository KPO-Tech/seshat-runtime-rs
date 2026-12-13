// The Rust host (`seshat-rs serve`) as a program beside the window: started on a free loopback port behind a token, with the app's data
// folder, stopped when the app quits. In the Tauri shell the host lives inside the app; here it is a sidecar, which is also what the
// web mode of the page already uses.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { createServer } from 'node:net'
import { randomBytes } from 'node:crypto'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const exe = process.platform === 'win32' ? 'seshat-rs.exe' : 'seshat-rs'

/** The program: `SESHAT_HOST_BIN`, else the debug or release build of the repository (in `CARGO_TARGET_DIR` when it is set). */
export function hostProgram(packagedDir) {
  const named = process.env.SESHAT_HOST_BIN
  if (named) return named
  const candidates = [
    packagedDir && join(packagedDir, exe),
    process.env.CARGO_TARGET_DIR && join(process.env.CARGO_TARGET_DIR, 'debug', exe),
    process.env.CARGO_TARGET_DIR && join(process.env.CARGO_TARGET_DIR, 'release', exe),
    resolve(here, '..', '..', '..', 'target', 'debug', exe),
    resolve(here, '..', '..', '..', 'target', 'release', exe)
  ].filter(Boolean)
  return candidates.find((candidate) => existsSync(candidate))
}

function freePort() {
  return new Promise((done, fail) => {
    const server = createServer()
    server.once('error', fail)
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address()
      server.close(() => done(port))
    })
  })
}

async function answers(origin, token) {
  try {
    const response = await fetch(`${origin}/api/v1/users/me/preferences`, { headers: { Authorization: `Bearer ${token}` } })
    return response.ok
  } catch {
    return false
  }
}

/** Starts the host on `dataDir`; resolves with where it listens, the token, and a function that stops it and waits for it. */
export async function startHost({ dataDir, program, extraArgs = [], env = {} }) {
  if (!program) throw new Error('the Rust host was not found: build it (`cargo build -p seshat-cli`) or set SESHAT_HOST_BIN')
  const port = await freePort()
  const token = randomBytes(24).toString('hex')
  const origin = `http://127.0.0.1:${port}`
  const child = spawn(program, ['serve', '--addr', `127.0.0.1:${port}`, '--data-dir', dataDir, '--token-stdin', ...extraArgs], {
    // The standard input is a pipe: the token goes first, then the host reads it until it closes, so that when this process
    // goes, however it goes, the host stops with it. The token is never on the command line, which every program of the person
    // can read, the agent's commands included.
    stdio: ['pipe', 'inherit', 'inherit'],
    env: { ...process.env, SESHAT_EXIT_WITH_PARENT: '1', ...env },
    windowsHide: true
  })
  // A host that stops as it starts closes the pipe: that is said below, not as an error of the window.
  child.stdin.on('error', () => {})
  child.stdin.write(`${token}\n`)
  let exited = false
  child.once('exit', () => {
    exited = true
  })
  for (let i = 0; i < 80; i += 1) {
    if (exited) throw new Error('the Rust host stopped as it started')
    if (await answers(origin, token)) return { origin, token, child, stop: () => stop(child) }
    await new Promise((later) => setTimeout(later, 250))
  }
  child.kill()
  throw new Error('the Rust host did not answer in 20 seconds')
}

/**
 * Stops the host: its input is closed, which it takes as the order to finish (it closes its browsers and ends its servers, which write down
 * what they hold), and it is killed if it takes longer than `grace`. Resolves once it has ended, or has been killed.
 */
export function stop(child, grace = 5000) {
  if (child.exitCode !== null || child.signalCode !== null) return Promise.resolve()
  return new Promise((done) => {
    const timer = setTimeout(() => {
      child.kill()
      done()
    }, grace)
    child.once('exit', () => {
      clearTimeout(timer)
      done()
    })
    child.stdin?.end()
  })
}
