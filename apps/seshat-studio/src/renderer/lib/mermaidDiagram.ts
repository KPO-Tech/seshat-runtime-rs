// Mermaid diagrams drawn with the app's look, and drawn while an answer streams.
//
// Mermaid computes its own shades from a few colours and reads no CSS variable, so the theme's diagram tokens
// (`--diagram-*` in tailwind.css) are read as plain colours at drawing time. Drawings are made one at a time (Mermaid
// keeps one configuration for the page) and kept by theme and text, so a message built again at the end of its
// stream shows its diagrams at once.

import type { MermaidConfig } from 'mermaid'

/** The diagram tokens, read as `#rrggbb`. */
type DiagramColors = {
  node: string
  stroke: string
  line: string
  text: string
  cluster: string
  accent: string
  surface: string
  muted: string
}

const TOKENS: Record<keyof DiagramColors, string> = {
  node: '--diagram-node',
  stroke: '--diagram-stroke',
  line: '--diagram-line',
  text: '--diagram-text',
  cluster: '--diagram-cluster',
  accent: '--diagram-accent',
  surface: '--surface-panel',
  muted: '--text-secondary',
}

const MAX_KEPT = 64

const kept = new Map<string, string>()
let queue: Promise<unknown> = Promise.resolve()
let drawings = 0

/**
 * A colour as `#rrggbb`. The browser writes a mixed colour as `color(srgb ...)`, which Mermaid cannot read: it is
 * painted on one pixel and read back.
 */
function plainColor(cssValue: string, context: CanvasRenderingContext2D): string {
  context.clearRect(0, 0, 1, 1)
  context.fillStyle = '#000'
  context.fillStyle = cssValue
  context.fillRect(0, 0, 1, 1)
  const [r, g, b] = context.getImageData(0, 0, 1, 1).data
  return `#${[r, g, b].map((part) => part.toString(16).padStart(2, '0')).join('')}`
}

/** The theme's diagram colours, as the page shows them now. */
export function diagramColors(): DiagramColors {
  const probe = document.createElement('span')
  probe.style.display = 'none'
  document.body.appendChild(probe)
  const canvas = document.createElement('canvas')
  canvas.width = 1
  canvas.height = 1
  const context = canvas.getContext('2d', { willReadFrequently: true })
  const colors = {} as DiagramColors
  for (const [name, token] of Object.entries(TOKENS) as Array<[keyof DiagramColors, string]>) {
    probe.style.color = `var(${token})`
    const value = getComputedStyle(probe).color
    colors[name] = context ? plainColor(value, context) : value
  }
  probe.remove()
  return colors
}

/** Whether a colour is dark (for Mermaid's own shading). */
function isDark(hex: string): boolean {
  const value = Number.parseInt(hex.slice(1), 16)
  const [r, g, b] = [(value >> 16) & 255, (value >> 8) & 255, value & 255]
  return 0.2126 * r + 0.7152 * g + 0.0722 * b < 128
}

/** Mermaid's configuration for these colours: its `base` theme, thin strokes, the app's font. */
export function diagramConfig(colors: DiagramColors): MermaidConfig {
  const font = getComputedStyle(document.documentElement).getPropertyValue('--font-sans').trim() || 'Inter, sans-serif'
  return {
    startOnLoad: false,
    // The text comes from a model, which untrusted pages may have steered: Mermaid's own cleaning stays on.
    securityLevel: 'strict',
    theme: 'base',
    fontFamily: font,
    themeVariables: {
      darkMode: isDark(colors.surface),
      background: colors.surface,
      fontFamily: font,
      fontSize: '14px',
      primaryColor: colors.node,
      primaryTextColor: colors.text,
      primaryBorderColor: colors.stroke,
      secondaryColor: colors.cluster,
      secondaryTextColor: colors.text,
      secondaryBorderColor: colors.accent,
      tertiaryColor: colors.cluster,
      tertiaryTextColor: colors.text,
      tertiaryBorderColor: colors.line,
      lineColor: colors.line,
      textColor: colors.text,
      titleColor: colors.text,
      clusterBkg: colors.cluster,
      clusterBorder: colors.line,
      edgeLabelBackground: colors.surface,
      nodeTextColor: colors.text,
      noteBkgColor: colors.cluster,
      noteTextColor: colors.text,
      noteBorderColor: colors.accent,
      actorBkg: colors.node,
      actorBorder: colors.stroke,
      actorTextColor: colors.text,
      actorLineColor: colors.line,
      signalColor: colors.line,
      signalTextColor: colors.text,
      labelBoxBkgColor: colors.node,
      labelBoxBorderColor: colors.stroke,
      labelTextColor: colors.text,
      loopTextColor: colors.muted,
      activationBkgColor: colors.cluster,
      activationBorderColor: colors.stroke,
      sequenceNumberColor: colors.surface,
      pieStrokeColor: colors.surface,
      pieOuterStrokeColor: colors.line,
      pieTitleTextColor: colors.text,
      pieSectionTextColor: colors.text,
      pieLegendTextColor: colors.text,
    },
    themeCSS: [
      '.node rect, .node polygon, .node circle, .node ellipse, .node path { stroke-width: 1px; }',
      '.flowchart-link, .edgePath .path, .messageLine0, .messageLine1, .relation { stroke-width: 1.2px; }',
      '.cluster rect { stroke-width: 1px; stroke-dasharray: 4 3; }',
      '.edgeLabel, .edgeLabel p { color: ' + colors.muted + '; font-size: 12px; }',
    ].join('\n'),
  }
}

/** What drawing a diagram gave: a picture, a reason it is not one, or nothing yet (a text that does not parse yet). */
export type Drawing = { svg: string } | { error: string } | null

function keep(key: string, svg: string) {
  kept.delete(key)
  kept.set(key, svg)
  while (kept.size > MAX_KEPT) {
    const oldest = kept.keys().next().value
    if (oldest === undefined) break
    kept.delete(oldest)
  }
}

/** A drawing already made of this text with these colours, if any. */
export function keptDrawing(code: string, colors: DiagramColors): string | undefined {
  return kept.get(`${JSON.stringify(colors)}\n${code}`)
}

/**
 * Draws `code`. While the answer streams (`final` false), a text Mermaid does not accept yet gives `null`, not an
 * error: the end of the block has not come. Drawings run one after another.
 */
export function drawDiagram(code: string, colors: DiagramColors, final: boolean): Promise<Drawing> {
  const key = `${JSON.stringify(colors)}\n${code}`
  const ready = kept.get(key)
  if (ready) return Promise.resolve({ svg: ready })
  const run = async (): Promise<Drawing> => {
    const { default: mermaid } = await import('mermaid')
    mermaid.initialize(diagramConfig(colors))
    // Parsed first: a failed drawing leaves an error picture in the page, a failed parse leaves nothing.
    const parsed = await mermaid.parse(code, { suppressErrors: true })
    if (!parsed) {
      if (!final) return null
      try {
        await mermaid.parse(code)
      } catch (error) {
        return { error: error instanceof Error ? error.message : String(error) }
      }
      return { error: 'The diagram could not be read.' }
    }
    drawings += 1
    try {
      const { svg } = await mermaid.render(`mermaid-drawing-${drawings}`, code)
      keep(key, svg)
      return { svg }
    } catch (error) {
      document.getElementById(`dmermaid-drawing-${drawings}`)?.remove()
      return final ? { error: error instanceof Error ? error.message : String(error) } : null
    }
  }
  const result = queue.then(run, run)
  queue = result.catch(() => undefined)
  return result
}
