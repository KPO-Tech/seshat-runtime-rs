import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  buildTokens,
  codeTokens,
  CODE_MIN_CONTRAST,
  contrastRatio,
  effectiveSurfaces,
  mix,
  parseHex,
  TEXT_MIN_CONTRAST,
  THEMES,
  themeById
} from './themes'

// The owner's rule (2026-11-22): orange stays the accent of the app; the colours around it — the whites, greys and inks of
// the pages — are true neutrals or lean cool (blue, or green for the green themes), never warm. A colour counts as warm
// here when its hue sits between red and yellow and it has enough saturation to show that cast at all: under 4 % it reads
// as a grey whatever its hue.

function hsl(hex: string): { h: number; s: number } {
  const [r, g, b] = parseHex(hex).map((value) => value / 255)
  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const d = max - min
  if (d === 0) return { h: 0, s: 0 }
  const l = (max + min) / 2
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
  const h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4
  return { h: h * 60, s }
}

function isWarm(hex: string): boolean {
  const { h, s } = hsl(hex)
  return s >= 0.04 && (h < 75 || h > 330)
}

// The tokens a page is made of, the accent aside: its surfaces, its borders and its three steps of text.
const NEUTRALS = [
  '--surface-root',
  '--surface-sidebar',
  '--surface-panel',
  '--surface-muted',
  '--border-soft',
  '--border-strong',
  '--text-primary',
  '--text-secondary',
  '--text-muted'
] as const

const CODE_COLOURS = [
  '--code-fg',
  '--code-punctuation',
  '--code-keyword',
  '--code-string',
  '--code-number',
  '--code-function',
  '--code-type',
  '--code-variable',
  '--code-tag'
] as const

/** The themes of Seshat's own group: the identity of the app, the ones a new install starts with. */
const SESHAT = THEMES.filter((theme) => theme.category === 'seshat')

describe("the pages of Seshat's own themes", () => {
  it('have no neutral that leans warm', () => {
    for (const theme of SESHAT) {
      const tokens = buildTokens(theme)
      for (const name of NEUTRALS) {
        expect(isWarm(tokens[name]), `${theme.id} ${name} ${tokens[name]} reads warm`).toBe(false)
      }
    }
  })

  it('keep the main text at 7:1 and the secondary at 4.5:1', () => {
    for (const theme of SESHAT) {
      const tokens = buildTokens(theme)
      expect(contrastRatio(tokens['--text-primary'], tokens['--surface-root']), `${theme.id} main text`).toBeGreaterThanOrEqual(7)
      expect(contrastRatio(tokens['--text-secondary'], tokens['--surface-root']), `${theme.id} secondary text`).toBeGreaterThanOrEqual(4.5)
    }
  })

  it("keep Seshat's orange as the accent of its two own appearances", () => {
    const dark = themeById('dark')!
    const light = themeById('light')!
    expect(buildTokens(dark)['--accent-primary']).toBe('#ef7c2f')
    expect(buildTokens(light)['--accent-primary']).toBe('#ef7c2f')
  })
})

// Contrast, the owner's second rule (2026-11-22): the quiet step of text and the accent, written as text, must reach the 4.5:1
// asked of body text on the surfaces they sit on. Measured before it: the light themes' muted text sat at 3.2 to 3.8 on the
// page, and Seshat's orange on a white page at 2.8 -- below even the 3 asked of large text and of an icon.

describe('the quiet text and the accent as text', () => {
  /** The surfaces the muted step sits on: the page, the sidebar and a card. */
  function pages(theme: (typeof THEMES)[number]): Array<{ label: string; bg: string }> {
    return effectiveSurfaces(theme).flatMap((surface) => [
      { label: 'page', bg: surface.root },
      { label: 'sidebar', bg: surface.sidebar },
      { label: 'card', bg: surface.panel }
    ])
  }

  /** The accent, as text, also sits on its own pale chips (the badges at 12 % of it); the muted step never does. */
  function accentSurfaces(theme: (typeof THEMES)[number]): Array<{ label: string; bg: string }> {
    return effectiveSurfaces(theme).flatMap((surface) => [
      { label: 'page', bg: surface.root },
      { label: 'sidebar', bg: surface.sidebar },
      { label: 'card', bg: surface.panel },
      { label: 'accent chip', bg: mix(surface.panel, theme.accent, 0.12) }
    ])
  }

  it('read at 4.5:1 on every surface of every theme', () => {
    for (const theme of THEMES) {
      const tokens = buildTokens(theme)
      for (const surface of pages(theme)) {
        expect(contrastRatio(tokens['--text-muted'], surface.bg), `${theme.id} muted on a ${surface.label} ${tokens['--text-muted']}`).toBeGreaterThanOrEqual(TEXT_MIN_CONTRAST)
      }
      for (const surface of accentSurfaces(theme)) {
        expect(contrastRatio(tokens['--accent-text'], surface.bg), `${theme.id} accent text on a ${surface.label} ${tokens['--accent-text']}`).toBeGreaterThanOrEqual(TEXT_MIN_CONTRAST)
      }
    }
  })

  it('keep the accent itself as the fill of every theme', () => {
    for (const theme of THEMES) expect(buildTokens(theme)['--accent-primary'], `${theme.id} accent`).toBe(theme.accent)
  })

  // Seshat Dark and Seshat Light keep their tokens in the stylesheet rather than going through buildTokens, so the same rule is
  // read from there: the file is the source for those two.
  describe('in Seshat Dark and Seshat Light, whose tokens are the stylesheet', () => {
    const css = readFileSync(new URL('../styles/tailwind.css', import.meta.url), 'utf8')

    function tokensOf(selector: string): Record<string, string> {
      const at = css.indexOf(`${selector} {`)
      expect(at, selector).toBeGreaterThan(-1)
      const body = css.slice(at, css.indexOf('\n}', at))
      const tokens: Record<string, string> = {}
      for (const line of body.split('\n')) {
        const match = line.match(/^\s+(--[\w-]+):\s*([^;]+);/)
        if (match) tokens[match[1]] = match[2].trim()
      }
      return tokens
    }

    for (const [name, selector] of [
      ['Seshat Dark', ':root'],
      ['Seshat Light', ':root[data-theme="light"]'],
      ['Seshat Light, following the system', ':root:not([data-theme])']
    ] as const) {
      it(`reads in ${name}`, () => {
        const tokens = tokensOf(selector)
        const surfaces = [tokens['--surface-root'], tokens['--surface-sidebar'], tokens['--surface-panel']]
        for (const bg of surfaces) {
          expect(contrastRatio(tokens['--text-muted'], bg), `${name} muted ${tokens['--text-muted']} on ${bg}`).toBeGreaterThanOrEqual(TEXT_MIN_CONTRAST)
          expect(contrastRatio(tokens['--accent-text'], bg), `${name} accent text ${tokens['--accent-text']} on ${bg}`).toBeGreaterThanOrEqual(TEXT_MIN_CONTRAST)
        }
        const chip = mix(tokens['--surface-panel'], tokens['--accent-primary'], 0.12)
        expect(contrastRatio(tokens['--accent-text'], chip), `${name} accent text ${tokens['--accent-text']} on its chip ${chip}`).toBeGreaterThanOrEqual(TEXT_MIN_CONTRAST)
      })
    }
  })
})

describe('the code of a theme', () => {
  it('takes the palette of its scheme, not the accent', () => {
    // Two dark themes with opposite accents (Carbon's orange, Tide's teal) and the default palette must give the same
    // keyword: the accent used to pull every code colour 18 % toward itself, so all code looked warm in an orange theme.
    const carbon = themeById('carbon')!
    const tide = themeById('tide')!
    expect(codeTokens(carbon)['--code-keyword']).toBe('#c586c0')
    expect(codeTokens(tide)['--code-keyword']).toBe('#c586c0')
  })

  it('reads on its own background in every theme', () => {
    for (const theme of THEMES) {
      const tokens = codeTokens(theme)
      for (const name of CODE_COLOURS) {
        expect(contrastRatio(tokens[name], tokens['--code-bg']), `${theme.id} ${name}`).toBeGreaterThanOrEqual(CODE_MIN_CONTRAST)
      }
      expect(contrastRatio(tokens['--code-comment'], tokens['--code-bg']), `${theme.id} --code-comment`).toBeGreaterThanOrEqual(3)
    }
  })
})
