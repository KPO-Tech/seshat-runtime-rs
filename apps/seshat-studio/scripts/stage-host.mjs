// Puts what the installer ships beside the window into `host/` (electron-builder copies it to `resources/host`): the Rust host program,
// the sandbox sidecar it starts, and pdfium when it was fetched (`make pdfium` equivalents). The host looks for the sidecar and for pdfium
// beside its own program, so the three go in one folder.
//   node scripts/stage-host.mjs <seshat-rs program> <seshat-sandboxd program> [pdfium folder]
import { copyFileSync, cpSync, existsSync, mkdirSync, rmSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const [host, sandbox, pdfium] = process.argv.slice(2)
if (!host || !sandbox) {
  console.error('usage: node scripts/stage-host.mjs <seshat-rs program> <seshat-sandboxd program> [pdfium folder]')
  process.exit(2)
}
const out = resolve(dirname(fileURLToPath(import.meta.url)), '..', 'host')
rmSync(out, { recursive: true, force: true })
mkdirSync(out, { recursive: true })
for (const program of [host, sandbox]) {
  if (!existsSync(program)) {
    console.error(`not found: ${program}`)
    process.exit(1)
  }
  copyFileSync(program, join(out, basename(program)))
}
if (pdfium && existsSync(pdfium)) cpSync(pdfium, join(out, 'pdfium'), { recursive: true })
console.log(`staged in ${out}`)
