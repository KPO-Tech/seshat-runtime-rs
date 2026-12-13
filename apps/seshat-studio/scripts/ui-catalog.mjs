// Writes the catalog of rich answer components that the prompt teaches (roadmap 14.16b) from what this app draws:
// crates/agent-prompt/catalog/rich_ui.json. `npm run ui-catalog -- --check` only compares, and fails when the file is
// out of date, so a component added here is taught or the check says so.
//
// The catalog's code is TypeScript that imports the drawing components: esbuild (Vite's own) bundles this app's code
// for Node into node_modules/.cache (the packages stay outside it and are found from there), and it is imported.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { build } from 'esbuild'

const studio = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const target = resolve(studio, '../../crates/agent-prompt/catalog/rich_ui.json')
const check = process.argv.includes('--check')

const entry = `
export { buildPromptSpec } from '@renderer/components/chat/richblocks/catalog/promptSpec'
export { DRAWN_COMPONENTS } from '@renderer/components/chat/richblocks/view/registry'
export { PROMPT_EXAMPLES } from '@renderer/components/chat/richblocks/catalog/examples'
export { SPEC_BY_NAME } from '@renderer/components/chat/richblocks/catalog/specs'
export { parseUi } from '@renderer/components/chat/richblocks/lang/parseUi'
`
const bundle = resolve(studio, 'node_modules/.cache/ui-catalog.mjs')
await build({
  stdin: { contents: entry, resolveDir: studio, loader: 'ts' },
  bundle: true,
  outfile: bundle,
  format: 'esm',
  platform: 'node',
  packages: 'external',
  tsconfig: resolve(studio, 'tsconfig.json'),
  jsx: 'automatic',
  loader: { '.css': 'empty', '.svg': 'empty', '.png': 'empty', '.woff2': 'empty' },
  // Vite's import.meta.glob (logos, translations) means nothing to the catalog either: an empty set of files.
  define: { 'import.meta.glob': '__noFiles', 'import.meta.env': '{}' },
  banner: { js: 'const __noFiles = () => ({});' },
  // A stylesheet a package imports means nothing to the catalog, and Node cannot load one.
  plugins: [
    {
      name: 'no-styles',
      setup(on) {
        on.onResolve({ filter: /\.css$/ }, (args) => ({ path: args.path, namespace: 'no-styles' }))
        on.onLoad({ filter: /.*/, namespace: 'no-styles' }, () => ({ contents: '', loader: 'js' }))
      }
    }
  ],
  logLevel: 'error'
})
const catalog = await import(pathToFileURL(bundle).href)

// What the Go desktop's test checked: every drawn component is described, and every example parses and uses only
// components that are taught.
const problems = []
for (const name of catalog.DRAWN_COMPONENTS) {
  if (!catalog.SPEC_BY_NAME.has(name)) problems.push(`${name} is drawn but not described`)
}
const spec = catalog.buildPromptSpec(catalog.DRAWN_COMPONENTS)
const taught = new Set(spec.components.map((component) => component.name))
const used = (node, into) => {
  if (Array.isArray(node)) node.forEach((child) => used(child, into))
  else if (node && typeof node === 'object' && node.kind === 'element') {
    into.add(node.name)
    Object.values(node.props).forEach((value) => used(value, into))
  }
}
for (const example of catalog.PROMPT_EXAMPLES) {
  const parsed = catalog.parseUi(example, { streaming: false })
  if (parsed.errors.length > 0 || !parsed.root) problems.push(`an example does not parse: ${example.slice(0, 60)}`)
  const names = new Set()
  used(parsed.root, names)
  for (const name of names) if (!taught.has(name)) problems.push(`an example uses ${name}, which is not taught`)
}
if (problems.length > 0) {
  console.error(problems.join('\n'))
  process.exit(1)
}

const next = `${JSON.stringify(spec, null, 2)}\n`
if (check) {
  let current = ''
  try {
    current = readFileSync(target, 'utf-8').replace(/\r\n/g, '\n')
  } catch {
    // missing: out of date
  }
  if (current !== next) {
    console.error(`${target} is out of date: run npm run ui-catalog`)
    process.exit(1)
  }
  console.log(`up to date: ${spec.components.length} components`)
} else {
  mkdirSync(dirname(target), { recursive: true })
  writeFileSync(target, next)
  console.log(`wrote ${target}: ${spec.components.length} components`)
}
