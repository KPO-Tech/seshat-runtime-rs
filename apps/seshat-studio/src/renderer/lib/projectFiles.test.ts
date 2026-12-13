import { describe, expect, it } from 'vitest'
import { documentViewerOf, fileKindOf } from './projectFiles'

describe('the documents the viewers draw', () => {
  it('hands each document to the viewer of its kind', () => {
    expect(documentViewerOf('Noubeia.pdf')).toBe('pdf')
    expect(documentViewerOf('refs/brief.DOCX')).toBe('docx')
    expect(documentViewerOf('deck.pptx')).toBe('pptx')
    expect(documentViewerOf('budget.xlsx')).toBe('xlsx')
  })

  it('draws nothing for the formats no viewer takes', () => {
    for (const name of ['old.doc', 'old.ppt', 'old.xls', 'text.odt', 'photo.png', 'SKILL.md']) {
      expect(documentViewerOf(name)).toBeNull()
    }
  })

  it('counts every document as one kind, so the viewer decides what is drawn', () => {
    expect(fileKindOf('photo.png')).toBe('image')
    for (const name of ['a.pdf', 'b.docx', 'c.pptx', 'd.xlsx', 'e.doc']) expect(fileKindOf(name)).toBe('document')
  })
})
