// The window's title bar: the system's buttons on Windows, in the colours and at the height the page says; none elsewhere.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createTitleBar } from './titlebar.mjs'

function fakeWindow() {
  const drawn = []
  return { drawn, isDestroyed: () => false, setTitleBarOverlay: (overlay) => drawn.push(overlay) }
}

const LOOK = { color: '#112233ff', symbolColor: '#aabbccff', height: 33 }

test('on Windows the window hides its title bar and has the system draw its buttons', () => {
  const { options } = createTitleBar({ platform: 'win32' })
  const made = options()
  assert.equal(made.titleBarStyle, 'hidden')
  assert.equal(made.frame, undefined)
  assert.equal(made.titleBarOverlay.height, 33)
  assert.match(made.titleBarOverlay.color, /^#[0-9a-f]{8}$/)
  assert.match(made.titleBarOverlay.symbolColor, /^#[0-9a-f]{8}$/)
})

test('elsewhere the window has no frame, and the page draws its own buttons', () => {
  for (const platform of ['linux', 'darwin']) {
    const bar = createTitleBar({ platform })
    assert.deepEqual(bar.options(), { frame: false })
    const window = fakeWindow()
    bar.style(window, LOOK)
    bar.zoom(window, 1.5)
    assert.deepEqual(window.drawn, [])
  }
})

test('the buttons take the page\'s colours, and its height at the zoom of the interface', () => {
  const bar = createTitleBar({ platform: 'win32' })
  const window = fakeWindow()
  bar.style(window, LOOK)
  assert.deepEqual(window.drawn.at(-1), LOOK)
  bar.zoom(window, 1.25)
  assert.deepEqual(window.drawn.at(-1), { ...LOOK, height: 41 })
  // A theme chosen while zoomed keeps the zoom.
  bar.style(window, { ...LOOK, color: '#00000000', height: 34 })
  assert.deepEqual(window.drawn.at(-1), { color: '#00000000', symbolColor: '#aabbccff', height: 43 })
  // A window made again starts with what is known.
  assert.deepEqual(bar.options().titleBarOverlay, window.drawn.at(-1))
  // No window, or one gone: nothing is drawn.
  bar.style(null, LOOK)
  bar.style({ isDestroyed: () => true }, LOOK)
})

test('what the page says is checked: colours of eight digits and a height a title bar may have', () => {
  const bar = createTitleBar({ platform: 'win32' })
  const window = fakeWindow()
  const wrong = [
    { ...LOOK, color: 'red' },
    { ...LOOK, color: '#112233' },
    { ...LOOK, symbolColor: '#112233ff; x' },
    { ...LOOK, symbolColor: undefined },
    { ...LOOK, height: 0 },
    { ...LOOK, height: 500 },
    { ...LOOK, height: '33' },
    { ...LOOK, height: Number.NaN }
  ]
  for (const look of wrong) assert.throws(() => bar.style(window, look), JSON.stringify(look))
  for (const factor of [0, -1, Number.NaN, '2', 20]) bar.zoom(window, factor)
  assert.deepEqual(window.drawn, [])
  assert.equal(bar.options().titleBarOverlay.height, 33)
})
