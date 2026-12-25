// The Format tab of the dock (phase 33, 33.11): how the chosen tile's words and frame look, and the page it is on.
import { useTranslation } from 'react-i18next'
import { AlignTextCenter, AlignTextLeft, AlignTextRight, BringToFront, SentToBack, TextBold, TextItalic } from '@icon-park/react'
import { inPage, textSize, toPx, toUnits, type Box, type Paper, type Tile } from './dashboardLayout'
import { hasBorder, isBare } from './TileCard'

const SIZES = [11, 12, 14, 16, 18, 24, 32, 40, 48]

type Props = {
  tile?: Tile
  pages: string[]
  page: number
  onChange: (change: Partial<Tile>) => void
  onMove: (page: number) => void
  onPageName: (name: string) => void
  paper: Paper
  onPaper: (paper: Paper) => void
  onStack: (to: 'front' | 'back') => void
}

export function FormatPane({ tile, pages, page, onChange, onMove, onPageName, paper, onPaper, onStack }: Props) {
  const { t } = useTranslation('chat')
  const field = 'h-7 rounded-[4px] border border-app-border-subtle bg-app-surface px-2 text-[12px] text-app-text'
  const row = (label: string, control: React.ReactNode) => (
    <label className="flex items-center justify-between gap-2">
      <span className="text-app-text-muted">{label}</span>
      {control}
    </label>
  )
  const toggle = (label: string, pressed: boolean, onClick: () => void, icon: React.ReactNode) => (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={pressed}
      onClick={onClick}
      className={`flex size-7 cursor-pointer items-center justify-center rounded-[4px] border-0 hover:bg-[var(--surface-hover)] ${pressed ? 'bg-[var(--surface-hover)] text-app-text' : 'bg-transparent text-app-text-muted'}`}
    >
      {icon}
    </button>
  )
  const heading = (text: string) => <div className="text-[12px] font-semibold">{text}</div>
  // The place and size of the chosen tile, in the page's pixels, as written by hand.
  const px = tile && toPx(tile)
  const number = (name: keyof Box, label: string) =>
    px &&
    row(
      label,
      <input
        key={`${name}-${Math.round(px[name])}`}
        type="number"
        defaultValue={Math.round(px[name])}
        onBlur={(event) => {
          const value = Number(event.target.value)
          if (event.target.value && value !== Math.round(px[name])) onChange(toUnits(inPage({ ...px, [name]: value }, Math.max(696, px.y + px.h))))
        }}
        onKeyDown={(event) => event.key === 'Enter' && event.currentTarget.blur()}
        className={`${field} w-20`}
      />
    )
  const words = tile?.kind === 'text' || tile?.kind === 'heading'
  const align = tile?.align ?? 'left'
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto p-3 text-[12px]">
      {!tile && (
        <>
          <p className="m-0 text-app-text-muted">{t('chat.analytics.formatPick')}</p>
          {heading(t('chat.analytics.formatPage'))}
          {row(
            t('chat.analytics.formatPageName'),
            <input key={page} defaultValue={pages[page - 1]} placeholder={t('chat.analytics.pageNumber', { n: page })} maxLength={60} onBlur={(event) => onPageName(event.target.value.trim())} className={`${field} w-32`} />
          )}
          {row(
            t('chat.analytics.formatPaper'),
            <select value={paper} onChange={(event) => onPaper(event.target.value as Paper)} className={`${field} w-32 cursor-pointer`}>
              <option value="white">{t('chat.analytics.formatWhite')}</option>
              <option value="dark">{t('chat.analytics.formatDark')}</option>
            </select>
          )}
        </>
      )}
      {tile && words && (
        <>
          {heading(t('chat.analytics.formatText'))}
          {row(
            t('chat.analytics.formatSize'),
            <select value={textSize(tile)} onChange={(event) => onChange({ fontSize: Number(event.target.value) })} className={`${field} w-20 cursor-pointer`}>
              {[...new Set([...SIZES, textSize(tile)])]
                .sort((a, b) => a - b)
                .map((size) => (
                  <option key={size} value={size}>
                    {size}
                  </option>
                ))}
            </select>
          )}
          <div className="flex gap-1">
            {toggle(t('chat.analytics.formatBold'), tile.bold ?? tile.kind === 'heading', () => onChange({ bold: !(tile.bold ?? tile.kind === 'heading') }), <TextBold size={14} />)}
            {toggle(t('chat.analytics.formatItalic'), !!tile.italic, () => onChange({ italic: !tile.italic }), <TextItalic size={14} />)}
            <span className="w-2" />
            {toggle(t('chat.analytics.formatLeft'), align === 'left', () => onChange({ align: 'left' }), <AlignTextLeft size={14} />)}
            {toggle(t('chat.analytics.formatCenter'), align === 'center', () => onChange({ align: 'center' }), <AlignTextCenter size={14} />)}
            {toggle(t('chat.analytics.formatRight'), align === 'right', () => onChange({ align: 'right' }), <AlignTextRight size={14} />)}
          </div>
        </>
      )}
      {tile && (
        <>
          {heading(t('chat.analytics.formatPlace'))}
          {number('x', 'X')}
          {number('y', 'Y')}
          {number('w', t('chat.analytics.formatWidth'))}
          {number('h', t('chat.analytics.formatHeight'))}
          <div className="flex gap-1">
            {toggle(t('chat.analytics.formatFront'), false, () => onStack('front'), <BringToFront size={14} />)}
            {toggle(t('chat.analytics.formatBack'), false, () => onStack('back'), <SentToBack size={14} />)}
          </div>
          {heading(t('chat.analytics.formatTile'))}
          {!words && tile.kind !== 'divider' && row(t('chat.analytics.formatShowTitle'), <input type="checkbox" checked={!tile.hideTitle} onChange={(event) => onChange({ hideTitle: !event.target.checked })} />)}
          {tile.kind !== 'divider' &&
            row(
              t('chat.analytics.formatBackground'),
              <select value={isBare(tile) ? 'transparent' : 'solid'} onChange={(event) => onChange({ background: event.target.value as 'solid' | 'transparent', border: hasBorder(tile) ? 'thin' : 'none' })} className={`${field} w-32 cursor-pointer`}>
                <option value="solid">{t('chat.analytics.formatSolid')}</option>
                <option value="transparent">{t('chat.analytics.formatTransparent')}</option>
              </select>
            )}
          {tile.kind !== 'divider' &&
            row(
              t('chat.analytics.formatBorder'),
              <select value={hasBorder(tile) ? 'thin' : 'none'} onChange={(event) => onChange({ border: event.target.value as 'thin' | 'none' })} className={`${field} w-32 cursor-pointer`}>
                <option value="thin">{t('chat.analytics.formatThin')}</option>
                <option value="none">{t('chat.analytics.formatNone')}</option>
              </select>
            )}
          {pages.length > 1 &&
            row(
              t('chat.analytics.formatPage'),
              <select value={page} onChange={(event) => onMove(Number(event.target.value))} className={`${field} w-32 cursor-pointer`}>
                {pages.map((name, index) => (
                  <option key={index} value={index + 1}>
                    {name || t('chat.analytics.pageNumber', { n: index + 1 })}
                  </option>
                ))}
              </select>
            )}
        </>
      )}
    </div>
  )
}
