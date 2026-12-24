import { describe, expect, it } from 'vitest'
import { privacyOf, withPrivacy } from './privacyMode'

describe('privacy mode of the engine', () => {
  it('reads the mode from the arguments, and is safe when it finds none', () => {
    expect(privacyOf(['serve.py', '--home', 'h', '--privacy', 'rows'])).toBe('rows')
    expect(privacyOf(['serve.py', '--privacy', 'shape'])).toBe('shape')
    expect(privacyOf(['serve.py'])).toBe('shape')
    expect(privacyOf(['serve.py', '--privacy', 'anything'])).toBe('shape')
    expect(privacyOf(undefined)).toBe('shape')
  })
  it('sets the mode in place or at the end, keeping the other arguments', () => {
    expect(withPrivacy(['serve.py', '--privacy', 'shape', '--home', 'h'], 'rows')).toEqual(['serve.py', '--privacy', 'rows', '--home', 'h'])
    expect(withPrivacy(['serve.py', '--home', 'h'], 'rows')).toEqual(['serve.py', '--home', 'h', '--privacy', 'rows'])
    expect(withPrivacy(['serve.py', '--privacy'], 'shape')).toEqual(['serve.py', '--privacy', 'shape'])
  })
})
