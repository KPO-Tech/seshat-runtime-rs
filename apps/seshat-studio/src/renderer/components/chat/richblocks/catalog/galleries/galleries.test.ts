import { describe, expect, it } from 'vitest'
import { parseUi } from '../../lang/parseUi'
import { GALLERIES } from './index'

describe('the galleries', () => {
  it('hold only examples the chat can draw, with no error', () => {
    for (const gallery of GALLERIES) {
      for (const example of gallery.examples) {
        const { root, errors } = parseUi(example.code, { streaming: false })
        expect({ gallery: gallery.id, title: example.title, drawn: root !== null, errors: errors.map((e) => e.message) }).toEqual({ gallery: gallery.id, title: example.title, drawn: true, errors: [] })
      }
    }
  })
})
