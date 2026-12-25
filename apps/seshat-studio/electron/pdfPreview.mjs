// A faithful preview of a Word or PowerPoint file (phase 32, A6): the file is turned into a PDF by LibreOffice when the machine has it, and
// the page draws that PDF with its PDF viewer, which keeps the layout and fits any width. The page's own drawing of these formats
// redraws shapes itself and distorts tables, charts and fonts, so it stays only as the fallback. The file comes as bytes (the page has read
// it from the session's folder through the host), never as a path: the shell reads nothing the page names.
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

const EXTENSIONS = new Set(['docx', 'doc', 'pptx', 'ppt', 'odt', 'odp', 'rtf'])
const MAX_BYTES = 80 * 1024 * 1024
const LIMIT_MS = 120_000

/** The LibreOffice program: named, else a place it is installed in, else the system's search path. Null when none is found. */
export function findSoffice({ env = process.env, platform = process.platform, exists = existsSync } = {}) {
  if (env.SESHAT_SOFFICE) return exists(env.SESHAT_SOFFICE) ? env.SESHAT_SOFFICE : null
  const places =
    platform === 'win32'
      ? [join(env.ProgramFiles ?? 'C:\\Program Files', 'LibreOffice', 'program', 'soffice.exe'), join(env['ProgramFiles(x86)'] ?? 'C:\\Program Files (x86)', 'LibreOffice', 'program', 'soffice.exe')]
      : platform === 'darwin'
        ? ['/Applications/LibreOffice.app/Contents/MacOS/soffice']
        : ['/usr/bin/soffice', '/usr/bin/libreoffice', '/usr/local/bin/soffice', '/opt/libreoffice/program/soffice']
  return places.find((place) => exists(place)) ?? null
}

/** Runs the program; resolves with its exit code, or -1 when it cannot start or runs past the limit (then it is stopped). */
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

/**
 * Starts LibreOffice once on the preview's own profile, so the first real preview does not pay for the profile's creation (about ten
 * seconds, against one afterwards). A tiny text file is converted and thrown away. Never throws; resolves with whether it worked.
 */
export async function warmUpPreview({ cacheDir, soffice = findSoffice(), run = runProgram }) {
  if (!soffice) return false
  const work = join(cacheDir, 'work-warm-up')
  try {
    await mkdir(work, { recursive: true })
    const source = join(work, 'warm.txt')
    await writeFile(source, 'warm')
    const code = await run(soffice, [profileArgument(cacheDir), '--headless', '--convert-to', 'pdf', '--outdir', work, source])
    return code === 0
  } catch {
    return false
  } finally {
    await rm(work, { recursive: true, force: true }).catch(() => {})
  }
}

function profileArgument(cacheDir) {
  return `-env:UserInstallation=file:///${join(cacheDir, 'lo-profile').replace(/\\/g, '/').replace(/^\//, '')}`
}

/**
 * The PDF of a document given as a data URL. `{ ok: true, dataUrl }`, or `{ ok: false, reason }` with `no-libreoffice`, `unsupported`,
 * `too-large` or `failed`. The PDF is kept in `cacheDir` under the hash of the bytes, so the same file is converted once.
 */
export function convertToPdf(job) {
  // The panel may ask twice for the same file at once (an effect that runs again): one conversion serves both, as two programs on one
  // profile and one work folder would spoil each other.
  const comma = typeof job.dataUrl === 'string' ? job.dataUrl.indexOf(',') : -1
  const key = comma < 0 ? null : `${job.cacheDir}|${job.extension}|${createHash('sha256').update(job.dataUrl.slice(comma + 1)).digest('hex')}`
  if (!key) return convertOnce(job)
  const running = inFlight.get(key)
  if (running) return running
  const started = convertOnce(job).finally(() => inFlight.delete(key))
  inFlight.set(key, started)
  return started
}

const inFlight = new Map()

async function convertOnce({ dataUrl, extension, cacheDir, soffice = findSoffice(), run = runProgram }) {
  const ext = String(extension ?? '').toLowerCase().replace(/^\./, '')
  if (!EXTENSIONS.has(ext)) return { ok: false, reason: 'unsupported' }
  const comma = typeof dataUrl === 'string' ? dataUrl.indexOf(',') : -1
  if (comma < 0 || !dataUrl.startsWith('data:')) return { ok: false, reason: 'failed' }
  const bytes = Buffer.from(dataUrl.slice(comma + 1), 'base64')
  if (bytes.length > MAX_BYTES) return { ok: false, reason: 'too-large' }
  const key = createHash('sha256').update(bytes).digest('hex').slice(0, 32)
  const cached = join(cacheDir, `${key}.pdf`)
  if (existsSync(cached)) return { ok: true, dataUrl: `data:application/pdf;base64,${(await readFile(cached)).toString('base64')}`, cached: true }
  if (!soffice) return { ok: false, reason: 'no-libreoffice' }
  const work = join(cacheDir, `work-${key}`)
  try {
    await mkdir(work, { recursive: true })
    const source = join(work, `document.${ext}`)
    await writeFile(source, bytes)
    // Its own profile folder: a LibreOffice the person has open would otherwise take the call and return before the file exists.
    const code = await run(soffice, [profileArgument(cacheDir), '--headless', '--convert-to', 'pdf', '--outdir', work, source])
    const made = join(work, 'document.pdf')
    if (code !== 0 || !existsSync(made)) return { ok: false, reason: 'failed' }
    await rename(made, cached)
    return { ok: true, dataUrl: `data:application/pdf;base64,${(await readFile(cached)).toString('base64')}`, cached: false }
  } catch {
    return { ok: false, reason: 'failed' }
  } finally {
    await rm(work, { recursive: true, force: true }).catch(() => {})
  }
}
