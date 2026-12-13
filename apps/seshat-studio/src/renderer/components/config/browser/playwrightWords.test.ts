import { describe, expect, it } from 'vitest'
import en from '@renderer/i18n/locales/en/config.json'
import fr from '@renderer/i18n/locales/fr/config.json'
import { playwrightWords } from './playwrightWords'

const said = (locale: unknown, key: string) => key.split('.').reduce((at, part) => (at as Record<string, unknown>)?.[part], locale)

describe('what the browser settings say in Studio', () => {
  it('speaks of the panel, and of no window, profile or browser of its own', () => {
    for (const found of [true, false]) {
      expect(playwrightWords(true, found)).toEqual({ intro: 'playwright.introApp', browserHint: 'playwright.browserInApp', ownWindow: false })
    }
    for (const locale of [en, fr]) {
      expect(said(locale, 'playwright.introApp')).not.toMatch(/Chrome|window opens|fenêtre Chrome/i)
    }
  })

  it('elsewhere speaks of the window it opens, as before', () => {
    expect(playwrightWords(false, true)).toEqual({ intro: 'playwright.intro', browserHint: 'playwright.browserFound', ownWindow: true })
    expect(playwrightWords(false, false).browserHint).toBe('playwright.browserMissing')
  })

  it('has every sentence in English and in French', () => {
    for (const inApp of [true, false]) {
      for (const found of [true, false]) {
        const words = playwrightWords(inApp, found)
        for (const locale of [en, fr]) {
          expect(said(locale, words.intro), words.intro).toBeTypeOf('string')
          expect(said(locale, words.browserHint), words.browserHint).toBeTypeOf('string')
        }
      }
    }
  })
})
