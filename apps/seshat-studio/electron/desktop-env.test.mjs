// Run with `npm run test:shell`.
import assert from 'node:assert/strict'
import { delimiter } from 'node:path'
import { test } from 'node:test'
import { betweenMarks, merged } from './desktop-env.mjs'

test('the PATH is read between the marks, whatever the shell printed around it', () => {
  assert.equal(betweenMarks('banner\n__SESHAT_PATH__/a:/b__SESHAT_PATH__\nbye'), '/a:/b')
  assert.equal(betweenMarks('nothing'), null)
  assert.equal(betweenMarks('__SESHAT_PATH____SESHAT_PATH__'), null)
})

test('the paths are merged once each, the current first, the empty ones dropped', () => {
  const out = merged(['/x', '', '/y'].join(delimiter), ['/y', '/z'].join(delimiter), []).split(delimiter)
  assert.deepEqual(out, ['/x', '/y', '/z'])
})
