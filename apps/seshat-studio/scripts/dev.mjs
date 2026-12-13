// Development: Vite for the page (hot reload) and Electron on it. Electron starts once the page answers.
import { spawn } from 'node:child_process'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'

const require = createRequire(import.meta.url)
const url = 'http://localhost:5188'
// Vite's package does not export its program: it is found from its package.json.
const vite = spawn(process.execPath, [join(dirname(require.resolve('vite/package.json')), 'bin', 'vite.js')], { stdio: 'inherit' })
vite.once('exit', (code) => process.exit(code ?? 0))

async function answers() {
  try {
    return (await fetch(url)).ok
  } catch {
    return false
  }
}
for (let i = 0; i < 120 && !(await answers()); i += 1) await new Promise((later) => setTimeout(later, 500))

const electron = spawn(require('electron'), ['.'], { stdio: 'inherit', env: { ...process.env, ELECTRON_RENDERER_URL: url } })
electron.once('exit', () => {
  vite.kill()
  process.exit(0)
})
