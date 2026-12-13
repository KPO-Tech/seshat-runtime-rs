// The file commands of the page (the same as the Tauri shell's `commands.rs`): a project's folders and files, counted and searched with
// the rules of `.gitignore`, the folders of tools left out.
import { readdir, readFile, stat } from 'node:fs/promises'
import { existsSync, statSync } from 'node:fs'
import { extname, join, relative } from 'node:path'
import ignore from 'ignore'

const MAX_READ_BYTES = 50 * 1024 * 1024
const MAX_TEXT_BYTES = 5 * 1024 * 1024
const COUNT_CAP = 20_000
const TOOL_FOLDERS = new Set(['node_modules', '.venv', 'venv', '__pycache__', '.next', '.cache', 'dist', 'build', 'target', '.idea', '.vscode'])
const MIME = { '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.svg': 'image/svg+xml', '.bmp': 'image/bmp', '.ico': 'image/x-icon', '.pdf': 'application/pdf' }

export async function readFileDataUrl(path) {
  const info = await stat(path)
  if (info.size > MAX_READ_BYTES) throw new Error(`\`${path}\` is larger than 50 MB`)
  const bytes = await readFile(path)
  return `data:${MIME[extname(path).toLowerCase()] ?? 'application/octet-stream'};base64,${bytes.toString('base64')}`
}

export const hasProjectContextFile = (project) => ['AGENTS.md', 'CLAUDE.md', 'SESHAT.md'].some((name) => existsSync(join(project, name)))
export const projectPathExists = (project) => {
  try {
    return statSync(project).isDirectory()
  } catch {
    return false
  }
}

/** The entries of a folder: folders first, then by name. */
export async function listDirectory(directory) {
  const entries = (await readdir(directory, { withFileTypes: true })).map((entry) => ({ name: entry.name, isDirectory: entry.isDirectory() }))
  entries.sort((a, b) => Number(b.isDirectory) - Number(a.isDirectory) || a.name.toLowerCase().localeCompare(b.name.toLowerCase()))
  return entries
}

export async function readTextFile(path) {
  const info = await stat(path)
  if (info.size > MAX_TEXT_BYTES) throw new Error(`\`${path}\` is larger than 5 MB`)
  return readFile(path, 'utf8')
}

/** Walks a project: hidden entries and the folders of tools left out, the `.gitignore` of each folder followed. Yields `{ path, directory, depth }`. */
async function* walk(root, rules = [], depth = 0, base = root) {
  let entries
  try {
    entries = await readdir(base, { withFileTypes: true })
  } catch {
    return
  }
  let here = rules
  if (entries.some((entry) => entry.name === '.gitignore' && entry.isFile())) {
    try {
      here = [...rules, { base, matcher: ignore().add(await readFile(join(base, '.gitignore'), 'utf8')) }]
    } catch {
      here = rules
    }
  }
  entries.sort((a, b) => a.name.localeCompare(b.name))
  for (const entry of entries) {
    if (entry.name.startsWith('.') || entry.name === '.git') continue
    const path = join(base, entry.name)
    const directory = entry.isDirectory()
    if (directory && TOOL_FOLDERS.has(entry.name)) continue
    const ignored = here.some((rule) => {
      const rel = relative(rule.base, path).replaceAll('\\', '/')
      return rel && !rel.startsWith('..') && rule.matcher.ignores(directory ? `${rel}/` : rel)
    })
    if (ignored) continue
    yield { path, directory, depth: depth + 1, name: entry.name }
    if (directory) yield* walk(root, here, depth + 1, path)
  }
}

export async function countFiles(directory) {
  let count = 0
  for await (const entry of walk(directory)) {
    if (!entry.directory && ++count >= COUNT_CAP) return { count, capped: true }
  }
  return { count, capped: false }
}

/** A project at a glance: how many files and bytes, the five last changed, when the folder was made. */
export async function scanProject(directory) {
  let count = 0
  let bytes = 0
  let capped = false
  const recent = []
  for await (const entry of walk(directory)) {
    if (entry.directory) continue
    count += 1
    try {
      const info = await stat(entry.path)
      bytes += info.size
      recent.push({ path: entry.path, name: entry.name, modifiedMs: Math.round(info.mtimeMs) })
    } catch {
      // a file that went meanwhile
    }
    if (count >= COUNT_CAP) {
      capped = true
      break
    }
  }
  recent.sort((a, b) => b.modifiedMs - a.modifiedMs)
  let createdMs = 0
  try {
    createdMs = Math.round((await stat(directory)).birthtimeMs)
  } catch {
    // the folder went
  }
  return { count, capped, bytes, recent: recent.slice(0, 5), createdMs }
}

/** The files and folders of a project whose name holds the query, at most 50. */
export async function searchFiles(directory, query) {
  const needle = query.trim().toLowerCase()
  if (!needle) return []
  const found = []
  for await (const entry of walk(directory)) {
    if (!entry.name.toLowerCase().includes(needle)) continue
    found.push({ path: entry.path, relativePath: relative(directory, entry.path).replaceAll('\\', '/'), name: entry.name, isDirectory: entry.directory })
    if (found.length >= 50) break
  }
  return found
}
