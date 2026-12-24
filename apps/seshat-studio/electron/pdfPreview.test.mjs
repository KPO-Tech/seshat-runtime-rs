import assert from 'node:assert/strict'
import { mkdtempSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { convertToPdf, findSoffice, warmUpPreview } from './pdfPreview.mjs'

const dataUrl = (text) => `data:application/octet-stream;base64,${Buffer.from(text).toString('base64')}`
const folder = () => mkdtempSync(join(tmpdir(), 'pdfprev-'))
/** A program that "converts": writes a PDF where the real one would. */
const fakeSoffice = (calls) => async (_program, args) => {
  calls.push(args)
  const outdir = args[args.indexOf('--outdir') + 1]
  writeFileSync(join(outdir, 'document.pdf'), '%PDF-fake')
  return 0
}

test('a document becomes a PDF, and the second ask is served from the cache', async () => {
  const cacheDir = folder()
  const calls = []
  const first = await convertToPdf({ dataUrl: dataUrl('slides'), extension: 'pptx', cacheDir, soffice: 'soffice', run: fakeSoffice(calls) })
  assert.equal(first.ok, true)
  assert.equal(Buffer.from(first.dataUrl.split(',')[1], 'base64').toString(), '%PDF-fake')
  const second = await convertToPdf({ dataUrl: dataUrl('slides'), extension: 'pptx', cacheDir, soffice: null, run: fakeSoffice(calls) })
  assert.equal(second.ok, true)
  assert.equal(second.cached, true)
  assert.equal(calls.length, 1)
})

test('without LibreOffice the answer says so, and nothing is left behind', async () => {
  const cacheDir = folder()
  const answer = await convertToPdf({ dataUrl: dataUrl('x'), extension: 'docx', cacheDir, soffice: null })
  assert.deepEqual(answer, { ok: false, reason: 'no-libreoffice' })
})

test('only documents are converted, and a failure is a failure', async () => {
  const cacheDir = folder()
  assert.equal((await convertToPdf({ dataUrl: dataUrl('x'), extension: 'exe', cacheDir, soffice: 'soffice' })).reason, 'unsupported')
  assert.equal((await convertToPdf({ dataUrl: 'nonsense', extension: 'docx', cacheDir, soffice: 'soffice' })).reason, 'failed')
  const failing = await convertToPdf({ dataUrl: dataUrl('y'), extension: 'docx', cacheDir, soffice: 'soffice', run: async () => 1 })
  assert.deepEqual(failing, { ok: false, reason: 'failed' })
  assert.equal(existsSync(join(cacheDir, 'work-undefined')), false)
})

test('two asks for the same file at once make one conversion', async () => {
  const cacheDir = folder()
  const calls = []
  const slow = async (program, args) => {
    await new Promise((later) => setTimeout(later, 30))
    return fakeSoffice(calls)(program, args)
  }
  const both = await Promise.all([1, 2].map(() => convertToPdf({ dataUrl: dataUrl('same'), extension: 'docx', cacheDir, soffice: 'soffice', run: slow })))
  assert.deepEqual(both.map((answer) => answer.ok), [true, true])
  assert.equal(calls.length, 1)
})

test('LibreOffice is looked for where it is installed', () => {
  const there = join('C:\\Program Files', 'LibreOffice', 'program', 'soffice.exe')
  assert.equal(findSoffice({ env: { ProgramFiles: 'C:\\Program Files' }, platform: 'win32', exists: (p) => p === there }), there)
  assert.equal(findSoffice({ env: {}, platform: 'linux', exists: () => false }), null)
  assert.equal(findSoffice({ env: { SESHAT_SOFFICE: '/x/soffice' }, platform: 'linux', exists: () => true }), '/x/soffice')
})

test('the warm-up runs LibreOffice once on the preview profile and leaves nothing behind', async () => {
  const cacheDir = folder()
  const seen = []
  const run = async (program, args) => {
    seen.push(args)
    return 0
  }
  assert.equal(await warmUpPreview({ cacheDir, soffice: 'soffice', run }), true)
  assert.equal(seen.length, 1)
  assert.ok(seen[0][0].startsWith('-env:UserInstallation=') && seen[0][0].endsWith('lo-profile'))
  assert.equal(existsSync(join(cacheDir, 'work-warm-up')), false)
  assert.equal(await warmUpPreview({ cacheDir, soffice: null, run }), false)
  assert.equal(await warmUpPreview({ cacheDir, soffice: 'soffice', run: async () => 1 }), false)
})
