import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { MarkdownView } from './MarkdownView'

const drawn = (text: string, math?: boolean) => renderToStaticMarkup(createElement(MarkdownView, { math, children: text }))

describe('a person\'s own message', () => {
  const script = 'set $PATH and $HOME, then $$ and \\(x\\)'

  it('draws no formula: every sign stays as typed', () => {
    const html = drawn(script, false)
    expect(html).not.toContain('katex')
    // The brackets of a formula are not turned into `$` either: Markdown alone reads them.
    expect(html).toContain('set $PATH and $HOME, then $$ and (x)')
  })

  it('keeps the rest of Markdown', () => {
    expect(drawn('**bold** and ~~gone~~', false)).toMatch(/<strong>bold<\/strong> and <del>gone<\/del>/)
  })
})

describe('text written by others', () => {
  const theirs = (text: string) => renderToStaticMarkup(createElement(MarkdownView, { untrusted: true, children: text }))
  const text = [
    '<img src="x" onerror="alert(1)"><script>alert(2)</script><iframe src="https://example.com"></iframe>',
    '[a script](javascript:alert(3)) ![remote](https://example.com/tracker.png) costs $5 and $10',
    '```seshat-ui\nroot = Callout("warning", "Drawn", "by others")\n```',
    '```mermaid\ngraph TD; A-->B\n```',
    '```chart\n{"type":"bar","data":{}}\n```',
  ].join('\n\n')

  it('runs nothing, fetches nothing, and draws no formula, component, chart or diagram', () => {
    const html = theirs(text)
    for (const bad of ['onerror', '<script', '<iframe', 'javascript:', 'katex', '<img', '<canvas']) {
      expect(html, bad).not.toContain(bad)
    }
    // A component stays the text it is (drawn, it would need a page and throw here), and a remote picture is a chip
    // with its address.
    expect(html).toContain('Callout')
    expect(html).toContain('https://example.com/tracker.png')
    expect(html).toContain('costs $5 and $10')
  })

  it('keeps the HTML of a page, as on GitHub', () => {
    expect(theirs('<details><summary>More</summary>inside</details>')).toContain('<summary>More</summary>')
  })
})

describe('an answer', () => {
  it('draws its formulas as before', () => {
    expect(drawn('the area $x^2$ grows')).toContain('katex')
  })
})
