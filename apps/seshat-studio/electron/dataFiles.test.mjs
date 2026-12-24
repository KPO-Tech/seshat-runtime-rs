import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { copyDataFiles, freeName } from './dataFiles.mjs'

const temp = () => mkdtempSync(join(tmpdir(), 'datafiles-'))

test('data files are copied into the folder, the others are left out and named', async () => {
  const from = temp()
  const to = temp()
  writeFileSync(join(from, 'visites.csv'), 'a;b\n1;2\n')
  writeFileSync(join(from, 'carte.parquet'), 'x')
  writeFileSync(join(from, 'notes.docx'), 'x')
  const done = await copyDataFiles([join(from, 'visites.csv'), join(from, 'carte.parquet'), join(from, 'notes.docx'), join(from, 'absent.csv')], to)
  assert.deepEqual(done.copied, ['visites.csv', 'carte.parquet'])
  assert.deepEqual(done.skipped, [{ name: 'notes.docx', reason: 'type' }, { name: 'absent.csv', reason: 'failed' }])
  assert.equal(readFileSync(join(to, 'visites.csv'), 'utf8'), 'a;b\n1;2\n')
})

test('a file that is already there is never overwritten: the copy gets a free name', async () => {
  const from = temp()
  const to = temp()
  writeFileSync(join(from, 'visites.csv'), 'new')
  writeFileSync(join(to, 'visites.csv'), 'old')
  const done = await copyDataFiles([join(from, 'visites.csv')], to)
  assert.deepEqual(done.copied, ['visites (2).csv'])
  assert.equal(readFileSync(join(to, 'visites.csv'), 'utf8'), 'old')
  assert.equal(freeName(to, 'visites.csv'), 'visites (3).csv')
  assert.equal(existsSync(join(to, 'visites (3).csv')), false)
})

test('a list that is not a list copies nothing', async () => {
  assert.deepEqual(await copyDataFiles(undefined, temp()), { copied: [], skipped: [] })
})
