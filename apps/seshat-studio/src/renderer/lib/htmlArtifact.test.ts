import { describe, expect, it } from 'vitest'
import { absoluteDocumentPath, announcedLocalPages, documentViewerFor } from './htmlArtifact'

describe('documentViewerFor', () => {
  it('names the viewer of a document the agent made', () => {
    expect(documentViewerFor('rapports/rapport.docx')).toBe('docx')
    expect(documentViewerFor('rapports/Deck.PPTX')).toBe('pptx')
    expect(documentViewerFor('a/b.xlsx')).toBe('xlsx')
    expect(documentViewerFor('a/b.pdf ')).toBe('pdf')
  })
  it('leaves any other file to the other cards', () => {
    expect(documentViewerFor('page.html')).toBeNull()
    expect(documentViewerFor('notes.docx.txt')).toBeNull()
    expect(documentViewerFor('image.png')).toBeNull()
  })
})

describe('absoluteDocumentPath', () => {
  it('keeps an absolute path and joins a relative one to the session folder', () => {
    expect(absoluteDocumentPath('C:\\p\\rapports\\a.docx', 'C:\\x')).toBe('C:\\p\\rapports\\a.docx')
    expect(absoluteDocumentPath('/home/a.pptx', undefined)).toBe('/home/a.pptx')
    expect(absoluteDocumentPath('rapports/a.docx', 'C:\\proj\\')).toBe('C:\\proj/rapports/a.docx')
    expect(absoluteDocumentPath('./rapports/a.docx', '/proj')).toBe('/proj/rapports/a.docx')
  })
  it('gives nothing without a folder, or for a path that climbs out of it', () => {
    expect(absoluteDocumentPath('rapports/a.docx', undefined)).toBeUndefined()
    expect(absoluteDocumentPath('../a.docx', '/proj')).toBeUndefined()
  })
})

describe('announcedLocalPages', () => {
  const call = (command: string, content: string, status = 'completed', isError = false) => ({
    type: 'tool_use', id: 't1', name: 'bash', input: { command }, _status: status, _result: { content, isError }
  })
  it('gives the address a skill printed when it launched its confirmation page', () => {
    const out = announcedLocalPages([call('python scripts/confirm_ui/launch.py --daemon', 'Confirm UI ready: http://127.0.0.1:5050')])
    expect(out).toEqual([{ toolId: 't1', url: 'http://127.0.0.1:5050' }])
  })
  it('ignores other commands, failed or running calls, and output without an address', () => {
    expect(announcedLocalPages([call('npm run dev', 'http://localhost:3000')])).toEqual([])
    expect(announcedLocalPages([call('confirm_ui', 'http://127.0.0.1:5050', 'running')])).toEqual([])
    expect(announcedLocalPages([call('confirm_ui', 'http://127.0.0.1:5050', 'completed', true)])).toEqual([])
    expect(announcedLocalPages([call('confirm_ui', 'no address here')])).toEqual([])
    expect(announcedLocalPages([call('confirm_ui', 'see http://evil.example:5050')])).toEqual([])
  })
})
