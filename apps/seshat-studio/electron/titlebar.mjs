// The window's title bar. The page draws it; on Windows the system draws the minimize, maximize and close buttons over it, so that its
// layouts open on the maximize button as on any window. Elsewhere the page draws its own buttons and the window has no frame.
const COLOUR = /^#[0-9a-f]{8}$/i

export function createTitleBar({ platform = process.platform } = {}) {
  const system = platform === 'win32'
  // Until the page says otherwise: the window's own background, and the height of the page's bar above its line.
  let look = { color: '#1e2128ff', symbolColor: '#c9ced8ff', height: 33 }
  let zoom = 1
  const overlay = () => ({ ...look, height: Math.round(look.height * zoom) })
  function draw(window) {
    if (system && window && !window.isDestroyed()) window.setTitleBarOverlay(overlay())
  }
  return {
    /** What the window is made with. */
    options: () => (system ? { titleBarStyle: 'hidden', titleBarOverlay: overlay() } : { frame: false }),
    /** The colours of the page's bar and of its symbols (`#rrggbbaa`), and its height in the page's own pixels. */
    style(window, { color, symbolColor, height } = {}) {
      const colours = [color, symbolColor].every((one) => typeof one === 'string' && COLOUR.test(one))
      if (!colours || !(Number.isInteger(height) && height >= 20 && height <= 80)) throw new Error('not the look of a title bar')
      look = { color, symbolColor, height }
      draw(window)
    },
    /** The zoom of the interface, which the page's bar follows and the system's buttons must too. */
    zoom(window, factor) {
      if (!(typeof factor === 'number' && factor >= 0.25 && factor <= 5)) return
      zoom = factor
      draw(window)
    }
  }
}
