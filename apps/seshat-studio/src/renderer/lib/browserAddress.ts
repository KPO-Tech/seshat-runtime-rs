// The schemes a browser writes without `//`, and that are still whole addresses.
const SCHEME_ONLY = /^(about|data|file|mailto|view-source):/i
// A scheme with its authority: a colon alone is not enough, since `example.com:8080` holds a port.
const SCHEME = /^[a-z][a-z0-9+.-]*:\/\//i
// The names that mean this computer: a browser reaches them over http, as https would ask for a certificate they have not got.
const LOCAL = /^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i
// A host carries a dot (`example.com`, `192.168.0.4`); a lone word (`llm`) is something to look up.
const DOT = /\./
// Where a lone word is looked up when the browser settings cannot be read. The host keeps the engines offered
// (`SEARCH_ENGINES`), the settings page shows them, and the panel hands the one chosen -- so the engine is a setting, not
// this line; it is the host's own default, Bing, which is also the first engine it offers (Google answers this browser
// with its captcha, 14.9d4i).
export const DEFAULT_SEARCH = 'https://www.bing.com/search?q='

/**
 * Where the browser panel's address bar sends what the person typed, or nothing for an empty field.
 *
 * An address that carries a scheme is kept as it is (`https://x.com`, `about:blank`, a mail link). A bare name is given the
 * scheme a browser would: `http` on this computer, `https` elsewhere -- so `example.com:8080` holds a port and not a scheme,
 * and `localhost:3000` is not answered with a certificate it does not have. A lone word, whose host has no dot, is a search
 * (`llm`, `how to rust`): the host only opens addresses, and `https://llm` is a host that cannot resolve. `search` is the
 * address its query goes to, as the browser settings give it.
 */
export function browserAddress(typed: string, search: string = DEFAULT_SEARCH): string | null {
  const address = typed.trim()
  if (!address) return null
  if (SCHEME.test(address) || SCHEME_ONLY.test(address)) return address
  if (LOCAL.test(address)) return `http://${address}`
  const host = address.split(/[/?#]/)[0]
  return DOT.test(host) ? `https://${address}` : `${search}${encodeURIComponent(address)}`
}
