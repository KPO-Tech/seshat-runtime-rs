import { describe, expect, it } from 'vitest'
import { hexOfChannels, SYSTEM_BUTTONS } from './useSystemButtons'

describe('the colour told to the shell', () => {
  it('is two digits for each channel, the opacity last, as the shell takes it', () => {
    expect(hexOfChannels([17, 34, 51, 255])).toBe('#112233ff')
    expect(hexOfChannels(new Uint8ClampedArray([0, 5, 160, 0]))).toBe('#0005a000')
  })
})

describe('the system\'s window buttons', () => {
  it('are not counted on outside the app, where the page draws its own', () => {
    expect(SYSTEM_BUTTONS).toBe(false)
  })
})

describe('shaded', () => {
  it('darkens a colour as a half black layer would, keeping its opacity', async () => {
    const { shaded } = await import('./useSystemButtons')
    expect(shaded('#ffffffff')).toBe('#808080ff')
    expect(shaded('#202020')).toBe('#101010ff')
    expect(shaded('#00000000')).toBe('#00000000')
    expect(shaded('not a colour')).toBe('not a colour')
  })
})
