// How a tile of a dashboard looks, shown and presented (phase 33, 33.10c): a result under its title, or an element written around the
// figures (a heading, a text, a divider). Edit mode draws the same frame and body.
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { isElement, textSize, TILE_CHROME, type Tile } from './dashboardLayout'
import { TileBody } from './TileBody'

/** A heading and a divider stand on the page itself unless asked otherwise. */
export const isBare = (tile: Tile): boolean => (tile.background ?? (tile.kind === 'heading' || tile.kind === 'divider' ? 'transparent' : 'solid')) === 'transparent'
export const hasBorder = (tile: Tile): boolean => (tile.border ? tile.border === 'thin' : !isBare(tile))

export const tileFrame = (tile: Tile): string =>
  `flex min-h-0 min-w-0 flex-col overflow-hidden rounded-[4px] border ${hasBorder(tile) ? 'border-app-border-subtle' : 'border-transparent'} ${isBare(tile) ? 'bg-transparent' : 'bg-app-surface'}`

/** How a heading's or a text's words are set. */
export const wordStyle = (tile: Tile): React.CSSProperties =>
  ({
    fontSize: textSize(tile),
    '--chat-font-size': `${textSize(tile)}px`,
    fontWeight: (tile.bold ?? tile.kind === 'heading') ? 700 : undefined,
    fontStyle: tile.italic ? 'italic' : undefined,
    textAlign: tile.align
  }) as React.CSSProperties

export function ElementBody({ tile }: { tile: Tile }) {
  if (tile.kind === 'heading')
    return (
      <div className="flex h-full items-center px-2 text-app-text" style={wordStyle(tile)}>
        <span className="min-w-0 flex-1 truncate">{tile.title}</span>
      </div>
    )
  if (tile.kind === 'divider')
    return (
      <div className="flex h-full items-center px-2">
        <hr className="m-0 w-full border-0 border-t border-[var(--border-strong)]" />
      </div>
    )
  return (
    <div className="h-full overflow-auto px-3 py-px" style={wordStyle(tile)}>
      <MarkdownView untrusted math={false}>
        {tile.text ?? ''}
      </MarkdownView>
    </div>
  )
}

export function TileCard({ project, tile, version, height, figure, style }: { project: string; tile: Tile; version: number; height: number; figure?: string; style?: React.CSSProperties }) {
  return (
    <section className={tileFrame(tile)} style={style}>
      {isElement(tile.kind) ? (
        <ElementBody tile={tile} />
      ) : (
        <>
          {!tile.hideTitle && <header className="shrink-0 truncate px-2 py-1 text-[11px] font-semibold text-app-text-muted">{tile.title}</header>}
          <div className={`min-h-0 flex-1 px-2 pb-1 ${tile.kind === 'chart' ? 'overflow-hidden' : 'overflow-auto'} ${tile.hideTitle ? 'pt-1' : ''}`}>
            <TileBody project={project} tile={tile} version={version} height={height - (tile.hideTitle ? 10 : TILE_CHROME)} figure={figure} />
          </div>
        </>
      )}
    </section>
  )
}
