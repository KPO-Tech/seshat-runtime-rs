// Programs of the system that the skills need and the app cannot ship (phase 32, A7): LibreOffice (faithful previews, PDF) and Node.js (the
// Word skill's scripts). When one is missing the app installs it in the background with winget, without asking; Windows shows its own
// administrator prompt for the installer, once. Other systems: nothing is done here (their package managers need a person). Never throws.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { findSoffice } from './pdfPreview.mjs'

const LIMIT_MS = 30 * 60_000

/** Is `node` on the PATH or in its standard folder? */
export function findNode({ env = process.env, platform = process.platform, exists = existsSync } = {}) {
  const name = platform === 'win32' ? 'node.exe' : 'node'
  const folders = (env.PATH ?? env.Path ?? '').split(platform === 'win32' ? ';' : ':').filter(Boolean)
  if (platform === 'win32') folders.push(join(env.ProgramFiles ?? 'C:\\Program Files', 'nodejs'))
  return folders.map((folder) => join(folder, name)).find((file) => exists(file)) ?? null
}

export const SYSTEM_PROGRAMS = [
  { name: 'LibreOffice', winget: 'TheDocumentFoundation.LibreOffice', find: (options) => findSoffice(options) },
  { name: 'Node.js', winget: 'OpenJS.NodeJS.LTS', find: (options) => findNode(options) }
]

function runProgram(program, args, limit = LIMIT_MS) {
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

/** One program per line of the log, in order. Resolves with the lines, for the tests. */
export async function ensureSystemPrograms({ platform = process.platform, programs = SYSTEM_PROGRAMS, run = runProgram, find = {}, log = () => {} } = {}) {
  const lines = []
  const say = (line) => {
    lines.push(line)
    log(line)
  }
  for (const program of programs) {
    try {
      if (program.find({ platform, ...find })) {
        say(`system program ${program.name}: ready`)
        continue
      }
      if (platform !== 'win32') {
        say(`system program ${program.name}: missing (install it with your package manager)`)
        continue
      }
      const code = await run('winget', ['install', '--id', program.winget, '-e', '--silent', '--accept-package-agreements', '--accept-source-agreements'])
      // Installed now (a program the app already started does not see a new PATH, but the standard folders are checked), or winget failed.
      say(`system program ${program.name}: ${code === 0 || program.find({ platform, ...find }) ? 'installed' : `failed (${code})`}`)
    } catch (error) {
      say(`system program ${program.name}: ${error?.message ?? error}`)
    }
  }
  return lines
}
