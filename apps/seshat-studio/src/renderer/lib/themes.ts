// The appearances the desktop offers, and the design tokens each one sets.
//
// A theme is a small seed (background, raised surface, text, accent, and whether it is light or dark); every token the
// interface reads (see tailwind.css) is derived from it, so a new theme is one line and the derived tokens keep their
// contrast. "dark" and "light" are Seshat's own identity (cool grey surfaces, orange accent) and are defined in
// tailwind.css; the others are presets in the spirit of Freebuff Desktop's list of appearance names (Apache-2.0,
// common/src/constants/freebuff-desktop-appearance.ts). Only the names and the idea come from there: the colours are
// ours. Nothing about the chosen appearance leaves the machine.

export type ColorScheme = 'light' | 'dark'

type ThemeCategory = 'seshat' | 'dark' | 'light' | 'custom'

/** A gradient behind the whole window: an angle and two to four colours. Built into CSS here, never taken as CSS from outside. */
type GradientWallpaper = { kind: 'gradient'; angle: number; stops: string[] }
/** A picture behind the whole window, as a data URL, dimmed by `dim` (0 to 0.8) so the interface stays readable. */
type ImageWallpaper = { kind: 'image'; dataUrl: string; dim: number }
export type Wallpaper = GradientWallpaper | ImageWallpaper

/** The colours of code, by kind of token. */
type SyntaxPalette = Record<'keyword' | 'string' | 'number' | 'function' | 'type' | 'variable' | 'tag', string>

export type ThemeSeed = {
  id: string
  label: string
  category?: ThemeCategory
  /** Behind the window. When there is one, the surfaces are translucent so it shows through. */
  wallpaper?: Wallpaper
  scheme: ColorScheme
  /** Window background. */
  bg: string
  /** Raised surfaces: cards, inputs, menus. */
  panel: string
  text: string
  accent: string
  /** Code colours the theme brings itself. Without them the base palette of its scheme is used, pulled toward the accent. */
  syntax?: SyntaxPalette
  /** Its own colour for information (links of the diagrams, notices); without it, its scheme's. */
  info?: string
  /** Its own colour for the small marks (section titles, page titles, the active item); without it, the accent. */
  mark?: string
}

type ThemeTokens = Record<`--${string}`, string>

// Seshat's own two appearances. Their tokens live in tailwind.css, so they are listed here for the picker only.
const SESHAT: ThemeSeed[] = [
  { id: 'dark', label: 'Seshat Dark', scheme: 'dark', bg: '#2a2d33', panel: '#33363d', text: '#e6e8ec', accent: '#ef7c2f' },
  { id: 'light', label: 'Seshat Light', scheme: 'light', bg: '#fbfcfd', panel: '#ffffff', text: '#0c182e', accent: '#ef7c2f' }
]

// A short list, chosen (2026-11-02): Seshat's own four, then a few dark and light ones from the most neutral to the most coloured. Each
// one is a different mood, not a different hue of the same one; REPLACED says where the ones taken out went.
const PRESETS: ThemeSeed[] = [
  // Seshat's own. Night: the blue-black of the Projects design (measured on it), with the orange of Seshat Dark, brighter. Shine: the
  // brightest light one, a near-white page with no tint of its own, and the orange a step deeper than the others.
  { id: 'seshat-night', label: 'Seshat Night', category: 'seshat', scheme: 'dark', bg: '#14171d', panel: '#1b1f26', text: '#e8eaee', accent: '#e26d1f' },
  { id: 'shine', label: 'Shine', category: 'seshat', scheme: 'light', bg: '#f9fafb', panel: '#ffffff', text: '#171a1f', accent: '#d17a22' },
  // Lapis & Gold (chosen 2026-11-19): the ink of a night sky, gold for what the person acts on, lapis blue for links and
  // diagrams, after the lapis and gold of Egyptian scribes. (Seshat Dark is the default dark theme of a new install.)
  // Calm light themes after the owner's example (2026-11-19): white cards, hairline borders, one dark muted colour for what is acted
  // on. Their pages are neutral or lean toward the theme's own colour (Forest green, the others cool grey), never warm: orange is the
  // accent, and a warm page turned every grey of the app orange around it (the owner, 2026-11-22).
  { id: 'forest', label: 'Forest', category: 'seshat', scheme: 'light', bg: '#f2f5f3', panel: '#fdfefd', text: '#18201b', accent: '#2f6b4f' },
  { id: 'cognac', label: 'Cognac', category: 'seshat', scheme: 'light', bg: '#f5f6f7', panel: '#ffffff', text: '#1c1e21', accent: '#9a5530' },
  // Mist (2026-11-19): a light grey that leans toward white, cool rather than warm, near-white cards, Seshat's orange. The
  // default light theme of a new install (the owner's choice).
  { id: 'mist', label: 'Mist', category: 'seshat', scheme: 'light', bg: '#eef0f3', panel: '#f9fafb', text: '#1e2228', accent: '#e26d1f' },
  { id: 'ink', label: 'Ink', category: 'seshat', scheme: 'light', bg: '#f4f6f8', panel: '#ffffff', text: '#191c20', accent: '#22211e', mark: '#d9692a' },
  { id: 'lapis', label: 'Lapis & Gold', category: 'seshat', scheme: 'dark', bg: '#11131c', panel: '#1b1f2e', text: '#e2e6ef', accent: '#e7b45a', info: '#4f74d9' },
  // Dark
  { id: 'carbon', label: 'Carbon', scheme: 'dark', bg: '#0c0c0d', panel: '#161617', text: '#e4e4e6', accent: '#d9622a' },
  { id: 'graphite', label: 'Graphite', scheme: 'dark', bg: '#1b1d24', panel: '#262933', text: '#e6e7e9', accent: '#5b86b8', wallpaper: { kind: 'gradient', angle: 140, stops: ['#3a3f55', '#23262f', '#15161b'] } },
  { id: 'mirage', label: 'Mirage', scheme: 'dark', bg: '#1f2430', panel: '#2a3040', text: '#d9dce4', accent: '#c7762a' },
  { id: 'tide', label: 'Tide', scheme: 'dark', bg: '#14232b', panel: '#1b303a', text: '#dbe9ee', accent: '#2a93b5' },
  { id: 'violet-hour', label: 'Violet hour', scheme: 'dark', bg: '#1f1a2e', panel: '#2b2440', text: '#e8e1f5', accent: '#9b6dff' },
  // One Dark Pro for VS Code (github.com/Binaryify/OneDark-Pro): its editor background, raised line and code colours, with Seshat's orange
  // as the accent instead of its blue. The text is a step lighter than its #abb2bf, which falls under the contrast the tests ask of every
  // theme (7 for the main text, 4.5 for the secondary).
  { id: 'one-dark', label: 'One Dark', scheme: 'dark', bg: '#282c34', panel: '#2c313a', text: '#bdc3ce', accent: '#e26d1f', syntax: { keyword: '#c678dd', string: '#98c379', number: '#d19a66', function: '#61afef', type: '#e5c07b', variable: '#e06c75', tag: '#e06c75' } },
  { id: 'dusk', label: 'Dusk', scheme: 'dark', bg: '#251a28', panel: '#352636', text: '#ecdfe3', accent: '#d9684a', wallpaper: { kind: 'gradient', angle: 160, stops: ['#7d3552', '#3a1c3a', '#231424'] } },
  // Light
  { id: 'paper', label: 'Paper', scheme: 'light', bg: '#f6f3ec', panel: '#fffefb', text: '#25221d', accent: '#8a5a2b' },
  { id: 'alpine', label: 'Alpine', scheme: 'light', bg: '#f2f6f9', panel: '#ffffff', text: '#14232d', accent: '#2b7bb9' },
  { id: 'blossom', label: 'Blossom', scheme: 'light', bg: '#fbf1f3', panel: '#fffafb', text: '#3a2330', accent: '#c94f7c' },
  { id: 'daybreak', label: 'Daybreak', scheme: 'light', bg: '#fdf3e0', panel: '#fffdf6', text: '#2f2a1b', accent: '#a36b05', wallpaper: { kind: 'gradient', angle: 150, stops: ['#ffe4bd', '#f3e8ff', '#c7dcf8'] } }
]

/** Presets taken out of the list, and the one kept that is closest to each: a stored choice of one of them moves there. */
export const REPLACED: Readonly<Record<string, string>> = {
  midnight: 'graphite',
  orbit: 'graphite',
  'after-rain': 'tide',
  aurora: 'tide',
  phosphor: 'carbon',
  kanagawa: 'mirage',
  nebula: 'violet-hour',
  ember: 'dusk',
  frost: 'alpine',
  seafoam: 'alpine',
  dune: 'paper',
  peach: 'daybreak',
  sherbet: 'blossom',
  lilac: 'blossom'
}

function withCategory(seed: ThemeSeed, fallback: ThemeCategory): ThemeSeed {
  return seed.category ? seed : { ...seed, category: fallback }
}

export const THEMES: readonly ThemeSeed[] = [
  ...SESHAT.map((seed) => withCategory(seed, 'seshat')),
  ...PRESETS.map((seed) => withCategory(seed, seed.scheme === 'dark' ? 'dark' : 'light'))
]

// Themes the person made (lib/customThemes.ts keeps them and calls setCustomThemes). They behave like presets everywhere.
let customThemes: readonly ThemeSeed[] = []

export function setCustomThemes(list: readonly ThemeSeed[]) {
  customThemes = list
}

export function allThemes(): readonly ThemeSeed[] {
  return [...THEMES, ...customThemes]
}

/** The ids a person can pick, as stored. "auto" follows the operating system and is not a theme of its own. */
type ThemeId = (typeof THEMES)[number]['id']

export function isThemeId(value: unknown): value is ThemeId {
  return typeof value === 'string' && allThemes().some((theme) => theme.id === value)
}

export function themeById(id: string): ThemeSeed | undefined {
  return allThemes().find((theme) => theme.id === id)
}

// ── Colour arithmetic ─────────────────────────────────────────────────────────

type Rgb = [number, number, number]

export function parseHex(hex: string): Rgb {
  const clean = hex.replace('#', '')
  const full = clean.length === 3 ? clean.split('').map((c) => c + c).join('') : clean
  return [0, 2, 4].map((i) => Number.parseInt(full.slice(i, i + 2), 16)) as Rgb
}

function toHex([r, g, b]: Rgb): string {
  return '#' + [r, g, b].map((v) => Math.round(Math.max(0, Math.min(255, v))).toString(16).padStart(2, '0')).join('')
}

/** `amount` of `b` mixed into `a` (0 gives a, 1 gives b). */
export function mix(a: string, b: string, amount: number): string {
  const [ar, ag, ab] = parseHex(a)
  const [br, bg, bb] = parseHex(b)
  return toHex([ar + (br - ar) * amount, ag + (bg - ag) * amount, ab + (bb - ab) * amount])
}

function rgba(hex: string, alpha: number): string {
  const [r, g, b] = parseHex(hex)
  return `rgba(${r}, ${g}, ${b}, ${alpha})`
}

function relativeLuminance(hex: string): number {
  const [r, g, b] = parseHex(hex).map((v) => {
    const s = v / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** WCAG contrast ratio between two colours, 1 to 21. */
export function contrastRatio(a: string, b: string): number {
  const [hi, lo] = [relativeLuminance(a), relativeLuminance(b)].sort((x, y) => y - x)
  return (hi + 0.05) / (lo + 0.05)
}

// ── Tokens ────────────────────────────────────────────────────────────────────

const STATUS: Record<ColorScheme, { success: string; warning: string; danger: string; info: string }> = {
  dark: { success: '#6faf7b', warning: '#d6a15f', danger: '#c96b5c', info: '#7d9ccf' },
  light: { success: '#41b883', warning: '#d99a25', danger: '#e05252', info: '#6485b8' }
}

// ── Code colours ──────────────────────────────────────────────────────────────

// The base syntax palettes (in the spirit of VS Code's Dark+ and Light+), pushed toward the theme's text colour until they
// read on the code background. Never toward the accent: that tinted every language with the theme's hue, so all code looked
// warm in a theme with an orange accent (the owner, 2026-11-22).
const SYNTAX: Record<ColorScheme, SyntaxPalette> = {
  dark: { keyword: '#c586c0', string: '#ce9178', number: '#b5cea8', function: '#dcdcaa', type: '#4ec9b0', variable: '#9cdcfe', tag: '#569cd6' },
  light: { keyword: '#af00db', string: '#a31515', number: '#098658', function: '#795e26', type: '#267f99', variable: '#001080', tag: '#800000' }
}

export const CODE_MIN_CONTRAST = 4.5

/** Mixes `color` toward `toward` until it reaches `minRatio` against `bg` (or `toward` itself is all that is left). */
export function ensureContrast(color: string, bg: string, toward: string, minRatio: number): string {
  let out = color
  for (let step = 1; step <= 10 && contrastRatio(out, bg) < minRatio; step++) out = mix(color, toward, step / 10)
  return out
}

/** The code background of a theme: a little darker than a dark window, a faint tint on a light one. */
function codeBackground(seed: ThemeSeed): string {
  return seed.scheme === 'dark' ? mix(seed.bg, '#000000', 0.16) : mix(seed.bg, seed.text, 0.05)
}

export function codeTokens(seed: ThemeSeed): ThemeTokens {
  const bg = codeBackground(seed)
  const base = seed.syntax ?? SYNTAX[seed.scheme]
  // A theme with its own code colours keeps them as they are; the others take the palette of their scheme as it is, and only
  // what would not read on the code background is pushed toward the text colour.
  const tone = (color: string) => ensureContrast(color, bg, seed.text, CODE_MIN_CONTRAST)
  return {
    '--code-bg': bg,
    '--code-fg': ensureContrast(seed.text, bg, seed.text, CODE_MIN_CONTRAST),
    '--code-comment': ensureContrast(mix(seed.text, seed.bg, 0.46), bg, seed.text, 3.2),
    '--code-punctuation': ensureContrast(mix(seed.text, seed.bg, 0.2), bg, seed.text, CODE_MIN_CONTRAST),
    '--code-keyword': tone(base.keyword),
    '--code-string': tone(base.string),
    '--code-number': tone(base.number),
    '--code-function': tone(base.function),
    '--code-type': tone(base.type),
    '--code-variable': tone(base.variable),
    '--code-tag': tone(base.tag)
  }
}

function rgbTriplet(hex: string): string {
  return parseHex(hex).join(', ')
}

/** Every token the interface reads, derived from the seed. */
/** How opaque each surface stays when a wallpaper is behind it: the window lets the most through, raised panels the least. */
const WALLPAPER_ALPHA = { root: 0.72, sidebar: 0.8, panel: 0.86, muted: 0.9 } as const

/** The CSS `background` of a wallpaper, built from checked values only. `fixed` keeps it still behind scrolling content (the window); a small preview wants it off. */
export function wallpaperCss(seed: ThemeSeed, fixed = true): string {
  const attach = fixed ? ' fixed' : ''
  const w = seed.wallpaper
  if (!w) return ''
  if (w.kind === 'gradient') {
    const stops = w.stops.map((stop) => parseHex(stop)).map(([r, g, b]) => `rgb(${r}, ${g}, ${b})`).join(', ')
    return `linear-gradient(${Math.round(w.angle)}deg, ${stops}) center / cover${attach}`
  }
  const veil = rgba(seed.bg, Math.min(0.8, Math.max(0, w.dim)))
  return `linear-gradient(${veil}, ${veil}), url("${w.dataUrl}") center / cover${attach}`
}

/**
 * The opaque colours the surfaces of a theme end up showing: its own when it has no wallpaper, and one set per wallpaper
 * colour when it has (a gradient stop, or the middle grey of a picture under its veil). What readability is judged on.
 * The sidebar is one of them because a light theme's sidebar is its darkest surface (the page pulled a step toward the
 * text), so it is where body text reads worst.
 */
export function effectiveSurfaces(seed: ThemeSeed): Array<{ root: string; sidebar: string; panel: string; muted: string }> {
  const muted = mix(seed.panel, seed.text, 0.08)
  const sidebar = seed.scheme === 'dark' ? mix(seed.bg, '#000000', 0.14) : mix(seed.bg, seed.text, 0.04)
  const w = seed.wallpaper
  if (!w) return [{ root: seed.bg, sidebar, panel: seed.panel, muted }]
  const behind = w.kind === 'gradient' ? w.stops : [mix('#808080', seed.bg, Math.min(0.8, Math.max(0, w.dim)))]
  return behind.map((stop) => ({
    root: mix(stop, seed.bg, WALLPAPER_ALPHA.root),
    sidebar: mix(stop, sidebar, WALLPAPER_ALPHA.sidebar),
    panel: mix(stop, seed.panel, WALLPAPER_ALPHA.panel),
    muted: mix(stop, muted, WALLPAPER_ALPHA.muted)
  }))
}

/**
 * The colour of text on the accent: white where white reads on it (3 or more, the contrast asked of large text and
 * controls), else the darker of the theme's background and text. A light accent (gold) takes the theme's ink.
 */
export function accentOn(seed: ThemeSeed): string {
  if (contrastRatio('#ffffff', seed.accent) >= 3) return '#ffffff'
  return contrastRatio(seed.bg, seed.accent) >= contrastRatio(seed.text, seed.accent) ? seed.bg : seed.text
}

/** The contrast body text is asked for (WCAG AA): the muted step and the accent written as text keep it. */
export const TEXT_MIN_CONTRAST = 4.5

/** The surfaces that decide whether text reads: the page, the sidebar and a card (a wallpaper counts at each of its
 *  stops). The sidebar is not between the other two: in a light theme it is the darkest of them. */
function textSurfaces(seed: ThemeSeed): string[] {
  return effectiveSurfaces(seed).flatMap((surface) => [surface.root, surface.sidebar, surface.panel])
}

function readsEverywhere(color: string, surfaces: string[]): boolean {
  return surfaces.every((surface) => contrastRatio(color, surface) >= TEXT_MIN_CONTRAST)
}

/**
 * The muted text of a theme: its own step toward the background (46 %), pulled back toward the text colour as far as it
 * must to read at 4.5:1 on the page and on a card. Measured on the light themes, that step sat at 3.2 to 3.8:1 -- timestamps,
 * the line under a title, a placeholder of a field -- so the quietest words of the interface were the hardest to read. It
 * never goes past 26 % (the secondary text's step is 28 %): the three steps of text keep their order, and One Dark -- whose
 * text is deliberately dim -- is the one theme where the two come within a hair of each other.
 */
export function textMuted(seed: ThemeSeed): string {
  const surfaces = textSurfaces(seed)
  for (let step = 0; step <= 10; step++) {
    const candidate = mix(seed.text, seed.bg, Math.max(0.26, 0.46 - step * 0.046))
    if (readsEverywhere(candidate, surfaces)) return candidate
  }
  return mix(seed.text, seed.bg, 0.26)
}

/**
 * The accent written as text: the accent pushed toward the theme's text colour until it reads at 4.5:1 on the page and on a
 * card. Fills keep the accent as it is (`--accent-primary`); this is the one for words (and for icons, which follow it).
 * Seshat's orange reads 2.8:1 on a white page, which is below even the 3 asked of large text.
 */
export function accentText(seed: ThemeSeed): string {
  // The pages it sits on, and the accent's own pale chips (the badges at 12 to 18 % of it), which read a touch worse (the --accent-subtle chips).
  const surfaces = textSurfaces(seed).flatMap((surface) => [surface, mix(surface, seed.accent, 0.12)])
  if (readsEverywhere(seed.accent, surfaces)) return seed.accent
  // Small steps: the first colour that reads, not one 10 % past it (the accent must stay recognisable as the accent).
  for (let step = 1; step <= 40; step++) {
    const candidate = mix(seed.accent, seed.text, step * 0.025)
    if (readsEverywhere(candidate, surfaces)) return candidate
  }
  return seed.text
}

export function buildTokens(seed: ThemeSeed): ThemeTokens {
  const dark = seed.scheme === 'dark'
  const status = { ...STATUS[seed.scheme], ...(seed.info ? { info: seed.info } : {}) }
  const sidebar = dark ? mix(seed.bg, '#000000', 0.14) : mix(seed.bg, seed.text, 0.04)
  const muted = mix(seed.panel, seed.text, 0.08)
  const over = seed.wallpaper !== undefined
  return {
    // Set only when there is a wallpaper: the body falls back to --surface-root without one (see tailwind.css).
    ...(over ? { '--wallpaper': wallpaperCss(seed) } : {}),
    '--surface-root': over ? rgba(seed.bg, WALLPAPER_ALPHA.root) : seed.bg,
    '--surface-sidebar': over ? rgba(sidebar, WALLPAPER_ALPHA.sidebar) : sidebar,
    '--surface-panel': over ? rgba(seed.panel, WALLPAPER_ALPHA.panel) : seed.panel,
    '--surface-muted': over ? rgba(muted, WALLPAPER_ALPHA.muted) : muted,
    '--border-soft': mix(seed.bg, seed.text, 0.14),
    '--border-strong': mix(seed.bg, seed.text, 0.22),
    '--text-primary': seed.text,
    '--text-secondary': mix(seed.text, seed.bg, 0.28),
    '--text-muted': textMuted(seed),
    '--accent-primary': seed.accent,
    '--accent-text': accentText(seed),
    '--accent-on': accentOn(seed),
    ...(seed.mark ? { '--accent-mark': seed.mark } : {}),
    '--accent-success': status.success,
    '--accent-warning': status.warning,
    '--accent-danger': status.danger,
    '--accent-info': status.info,
    '--surface-hover': rgba(seed.text, 0.05),
    '--surface-menu': rgba(seed.panel, 0.98),
    '--accent-subtle': rgba(seed.accent, 0.12),
    '--color-success-rgb': rgbTriplet(status.success),
    '--color-error-rgb': rgbTriplet(status.danger),
    '--color-info-rgb': rgbTriplet(status.info),
    ...codeTokens(seed)
  }
}

function block(selector: string, tokens: ThemeTokens): string {
  const body = Object.entries(tokens).map(([name, value]) => `  ${name}: ${value};`).join('\n')
  return `${selector} {\n${body}\n}`
}

/** The CSS of the themes the person made. */
export function customThemesCss(list: readonly ThemeSeed[]): string {
  return list.map((seed) => block(`:root[data-theme="${seed.id}"]`, buildTokens(seed))).join('\n')
}

/**
 * The CSS of every preset (all their tokens), and the code colours of Seshat's own two themes (their other tokens are
 * in tailwind.css). Seshat Dark is the default; Seshat Light applies on its own id and, with no theme chosen, when the
 * system is light.
 */
export function presetsCss(): string {
  const [dark, light] = SESHAT
  return [
    block(':root', codeTokens(dark)),
    block(':root[data-theme="light"]', codeTokens(light)),
    `@media (prefers-color-scheme: light) {\n${block(':root:not([data-theme])', codeTokens(light))}\n}`,
    ...PRESETS.map((seed) => block(`:root[data-theme="${seed.id}"]`, buildTokens(seed)))
  ].join('\n')
}
