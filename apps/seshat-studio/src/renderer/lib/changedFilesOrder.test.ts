import { describe, expect, it } from 'vitest'
import { mostWantedFirst, type ChangedFile } from './changedFiles'

const file = (path: string, status: ChangedFile['status'] = 'created'): ChangedFile => ({ path, name: path, status, linesAdded: 0, linesRemoved: 0 })

describe('mostWantedFirst', () => {
  it('puts what was delivered before the working files', () => {
    const paths = mostWantedFirst([
      file('p/notes.log'), file('p/icons/a.svg'), file('p/run.py'), file('p/README.md'), file('p/backup/old.pptx'),
      file('p/gone.pdf', 'deleted'), file('p/page.html'), file('p/exports/deck.pptx'),
    ]).map((item) => item.path)
    expect(paths).toEqual(['p/exports/deck.pptx', 'p/page.html', 'p/README.md', 'p/run.py', 'p/notes.log', 'p/icons/a.svg', 'p/backup/old.pptx', 'p/gone.pdf'])
  })
})
