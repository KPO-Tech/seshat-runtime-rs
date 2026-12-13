import { describe, expect, it } from 'vitest'
import { browserAddress } from './browserAddress'

describe('the address typed in the browser panel', () => {
  it('gives a bare name the scheme a browser would', () => {
    expect(browserAddress('example.com:8080')).toBe('https://example.com:8080')
    expect(browserAddress('example.com')).toBe('https://example.com')
    expect(browserAddress('192.168.0.4:8080/admin')).toBe('https://192.168.0.4:8080/admin')
    expect(browserAddress('localhost:3000')).toBe('http://localhost:3000')
    expect(browserAddress('  seshat.dev/docs  ')).toBe('https://seshat.dev/docs')
  })

  it('keeps an address that already carries its scheme', () => {
    expect(browserAddress('https://x.com')).toBe('https://x.com')
    expect(browserAddress('http://localhost:3000/app')).toBe('http://localhost:3000/app')
    expect(browserAddress('about:blank')).toBe('about:blank')
    expect(browserAddress('mailto:someone@example.com')).toBe('mailto:someone@example.com')
  })

  it('searches a lone word, since a host with no dot cannot be reached', () => {
    expect(browserAddress('llm')).toBe('https://www.bing.com/search?q=llm')
    expect(browserAddress('how to rust')).toBe('https://www.bing.com/search?q=how%20to%20rust')
    // The engine comes from the browser settings; only its query goes to it.
    expect(browserAddress('llm', 'https://search.brave.com/search?q=')).toBe('https://search.brave.com/search?q=llm')
    expect(browserAddress('example.com', 'https://search.brave.com/search?q=')).toBe('https://example.com')
  })

  it('answers nothing for an empty field', () => {
    expect(browserAddress('')).toBeNull()
    expect(browserAddress('   ')).toBeNull()
  })
})
