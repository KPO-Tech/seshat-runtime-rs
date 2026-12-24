// Files of data put into a project (Analytics home, phase 33, 33.3a): copied into the project's folder, never over a file that is there.
import { copyFile } from 'node:fs/promises'
import { existsSync } from 'node:fs'
import { basename, extname, join } from 'node:path'

/** What the engine reads; anything else is left out and said so. */
export const DATA_SUFFIXES = new Set(['.csv', '.tsv', '.txt', '.xlsx', '.xlsm', '.parquet'])

/** A name that is free in the folder: `visites.csv`, then `visites (2).csv`, `visites (3).csv`... */
export function freeName(directory, name) {
  if (!existsSync(join(directory, name))) return name
  const dot = extname(name)
  const stem = name.slice(0, name.length - dot.length)
  for (let n = 2; ; n += 1) {
    const candidate = `${stem} (${n})${dot}`
    if (!existsSync(join(directory, candidate))) return candidate
  }
}

/** Copies the files into the folder. Answers what was copied (new names) and what was left out (not a data file, or it failed). */
export async function copyDataFiles(filePaths, directory) {
  const copied = []
  const skipped = []
  for (const source of Array.isArray(filePaths) ? filePaths : []) {
    const name = basename(String(source))
    if (!DATA_SUFFIXES.has(extname(name).toLowerCase())) {
      skipped.push({ name, reason: 'type' })
      continue
    }
    const target = freeName(directory, name)
    try {
      await copyFile(source, join(directory, target), 1) // COPYFILE_EXCL: it fails rather than overwrite
      copied.push(target)
    } catch {
      skipped.push({ name, reason: 'failed' })
    }
  }
  return { copied, skipped }
}
