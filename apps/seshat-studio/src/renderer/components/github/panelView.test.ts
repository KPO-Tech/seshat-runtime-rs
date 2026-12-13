import { describe, expect, it } from 'vitest'
import { parsePatch, sideBySide } from './diff'
import { ago, checkState, fileSize, matchPaths, neverStarted, placeUrl, preferredBranch, subject, timeline, type Shown } from './panelView'
import { answersOf, remember, remembered } from './readCache'

const PATCH = `@@ -1,3 +1,3 @@ fn main
 a
-b
-c
+B
 d
@@ -10 +10,2 @@
-x
+y
+z
\\ No newline at end of file`

describe('a patch', () => {
  it('numbers the lines before and after the change', () => {
    const lines = parsePatch(PATCH)
    expect(lines.slice(0, 5)).toEqual([
      { kind: 'hunk', text: '@@ -1,3 +1,3 @@ fn main' },
      { kind: 'same', before: 1, after: 1, text: 'a' },
      { kind: 'del', before: 2, text: 'b' },
      { kind: 'del', before: 3, text: 'c' },
      { kind: 'add', after: 2, text: 'B' },
    ])
    expect(lines[5]).toEqual({ kind: 'same', before: 4, after: 3, text: 'd' })
    expect(lines.at(-1)).toEqual({ kind: 'note', text: 'No newline at end of file' })
    expect(lines.filter((line) => line.kind === 'add').at(-1)).toEqual({ kind: 'add', after: 11, text: 'z' })
  })

  it('faces what was removed with what took its place', () => {
    const rows = sideBySide(parsePatch(PATCH))
    const pairs = rows.map((row) => (row.kind === 'pair' ? [row.left?.text, row.right?.text] : row.kind))
    expect(pairs).toEqual(['hunk', ['a', 'a'], ['b', 'B'], ['c', undefined], ['d', 'd'], 'hunk', ['x', 'y'], [undefined, 'z'], 'note'])
  })
})

describe('the panel', () => {


  it('finds files by the words typed, names first', () => {
    const paths = ['docs/host.md', 'host/src/lib.rs', 'src/host.rs', 'other']
    expect(matchPaths(paths, 'host rs')).toEqual(['src/host.rs', 'host/src/lib.rs'])
    expect(matchPaths(paths, '  ')).toEqual([])
    expect(matchPaths(paths, 'host', 1)).toEqual(['docs/host.md'])
  })

  it('orders what was said, and leaves out a review that says nothing by itself', () => {
    const at = (id: number, created_at: string) => ({ id, created_at, html_url: '' })
    const items = timeline({
      comments: [at(1, '2026-01-03')],
      reviews: [
        { id: 2, state: 'COMMENTED', body: '', submitted_at: '2026-01-01', html_url: '' },
        { id: 3, state: 'APPROVED', body: '', submitted_at: '2026-01-04', html_url: '' },
        { id: 4, state: 'PENDING', body: 'draft', html_url: '' },
      ],
      line_comments: [{ ...at(5, '2026-01-02'), path: 'a' }],
    })
    expect(items.map((item) => item.kind)).toEqual(['line', 'comment', 'review'])
  })

  it('says how long ago, and the first line of a message', () => {
    const now = Date.parse('2026-01-10T00:00:00Z')
    expect(ago('2026-01-08T00:00:00Z', 'en', now)).toBe('2 days ago')
    expect(ago(null, 'en', now)).toBe('')
    expect(subject('fix: a\n\nbody')).toBe('fix: a')
  })

  it('says where a run stands, and a size', () => {
    expect(checkState('queued', 'success')).toBe('pending')
    expect(checkState('completed', 'success')).toBe('passing')
    expect(checkState('completed', 'timed_out')).toBe('failing')
    expect(checkState('completed', 'skipped')).toBe('neutral')
    expect(fileSize(900, 'en')).toBe('900 byte')
    expect(fileSize(3 * 1024 * 1024 + 200 * 1024, 'en')).toBe('3.2 MB')
  })

  it('forgets the answers read with another account', () => {
    answersOf('a')
    remember('k', 1)
    answersOf('a')
    expect(remembered('k')).toBe(1)
    answersOf('b')
    expect(remembered('k')).toBeNull()
  })
})

describe('the branch Source and History open on', () => {
  const branches = { names: ['main', 'dev'], fallback: 'main' }

  it("is the project's own when GitHub has it, else the default one", () => {
    expect(preferredBranch({ ...branches, local: 'dev' })).toBe('dev')
    expect(preferredBranch({ ...branches, local: 'not-pushed' })).toBe('main')
    expect(preferredBranch({ ...branches, local: null })).toBe('main')
  })
})

describe("the page of GitHub of what is shown", () => {
  const nothing: Shown = {
    tab: 'source', source: { file: null }, history: { commit: null, compare: null },
    pulls: { open: null }, issues: { open: null }, actions: { run: null },
  }
  const url = (shown: Partial<Shown>, at = 'feat/a b') => placeUrl('https://github.com/o/r', { ...nothing, ...shown }, at)

  it('is the branch of Source, or the file read on it', () => {
    expect(url({})).toBe('https://github.com/o/r/tree/feat/a%20b')
    expect(url({ source: { file: 'src/a#b.rs' } })).toBe('https://github.com/o/r/blob/feat/a%20b/src/a%23b.rs')
  })

  it('is the commit, the comparison or the history of a branch', () => {
    expect(url({ tab: 'history' }, 'dev')).toBe('https://github.com/o/r/commits/dev')
    expect(url({ tab: 'history', history: { commit: null, compare: 'main' } }, 'dev')).toBe('https://github.com/o/r/compare/main...dev')
    expect(url({ tab: 'history', history: { commit: null, compare: 'dev' } }, 'dev')).toBe('https://github.com/o/r/commits/dev')
    expect(url({ tab: 'history', history: { commit: 'abc', compare: 'main' } }, 'dev')).toBe('https://github.com/o/r/commit/abc')
  })

  it('is the one open, else its list', () => {
    expect(url({ tab: 'pulls' })).toBe('https://github.com/o/r/pulls')
    expect(url({ tab: 'pulls', pulls: { open: 7 } })).toBe('https://github.com/o/r/pull/7')
    expect(url({ tab: 'issues' })).toBe('https://github.com/o/r/issues')
    expect(url({ tab: 'issues', issues: { open: 8 } })).toBe('https://github.com/o/r/issues/8')
    expect(url({ tab: 'actions' })).toBe('https://github.com/o/r/actions')
    expect(url({ tab: 'actions', actions: { run: { url: 'https://github.com/o/r/actions/runs/9' } } })).toBe('https://github.com/o/r/actions/runs/9')
    expect(url({ tab: 'releases' })).toBe('https://github.com/o/r/releases')
  })
})

describe('a job GitHub never started', () => {
  it('ended with no step, and was not skipped', () => {
    expect(neverStarted({ status: 'completed', conclusion: 'failure', steps: [] })).toBe(true)
    expect(neverStarted({ status: 'completed', conclusion: 'skipped', steps: [] })).toBe(false)
    expect(neverStarted({ status: 'completed', conclusion: 'failure', steps: [{}] })).toBe(false)
    expect(neverStarted({ status: 'queued', conclusion: null, steps: [] })).toBe(false)
  })
})
