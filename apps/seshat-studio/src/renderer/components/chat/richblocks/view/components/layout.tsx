import type { ComponentType } from 'react'
import { useState } from 'react'
import type { ComponentProps } from '../NodeView'
import { NodeList } from '../NodeView'
import { isNode } from '../../lang/parseUi'
import { RichIcon } from '../icons/RichIcon'
import { TONE_BOX, toneOf } from '../tones'

const GAP = { sm: 'gap-2', md: 'gap-3', lg: 'gap-5' } as const

function Stack({ props }: ComponentProps) {
  const row = props.direction === 'row'
  const gap = GAP[props.gap as keyof typeof GAP] ?? GAP.md
  return (
    <div className={`my-3 flex ${row ? 'flex-row flex-wrap items-stretch [&>*]:min-w-[14rem] [&>*]:flex-1' : 'flex-col'} ${gap}`}>
      <NodeList nodes={props.children} />
    </div>
  )
}

function Card({ props }: ComponentProps) {
  return (
    <div className={`my-3 flex flex-col gap-2.5 rounded-lg border p-3.5 ${TONE_BOX[toneOf(props.tone)]}`}>
      {(typeof props.title === 'string' || typeof props.icon === 'string') && (
        <div className="flex items-center gap-2 text-[13px] font-semibold text-app-text">
          {typeof props.icon === 'string' && <RichIcon name={props.icon} size={18} className="text-app-text-secondary" />}
          {typeof props.title === 'string' && props.title}
        </div>
      )}
      <NodeList nodes={props.children} />
    </div>
  )
}

function Section({ props }: ComponentProps) {
  const collapsible = props.collapsible === true
  const [open, setOpen] = useState(props.open !== false)
  const shown = !collapsible || open
  return (
    <section className="my-3 flex flex-col gap-2">
      <button
        type="button"
        disabled={!collapsible}
        aria-expanded={shown}
        onClick={() => setOpen((value) => !value)}
        className="flex items-center gap-1.5 border-0 bg-transparent p-0 text-left text-[14px] font-semibold text-app-text enabled:cursor-pointer"
      >
        {collapsible && <span className={`text-[10px] text-app-text-muted transition-transform ${shown ? 'rotate-90' : ''}`}>{'>'}</span>}
        {String(props.title)}
      </button>
      {shown && <NodeList nodes={props.children} />}
    </section>
  )
}

function Tabs({ props }: ComponentProps) {
  const tabs = (Array.isArray(props.tabs) ? props.tabs : []).filter(isNode)
  const [active, setActive] = useState(0)
  if (tabs.length === 0) return null
  const current = Math.min(active, tabs.length - 1)
  return (
    <div className="my-3 flex flex-col gap-2">
      <div role="tablist" className="flex flex-wrap gap-1 border-b border-app-border-subtle">
        {tabs.map((tab, index) => (
          <button
            key={index}
            type="button"
            role="tab"
            aria-selected={index === current}
            onClick={() => setActive(index)}
            className={`-mb-px cursor-pointer border-0 border-b-2 bg-transparent px-3 py-1.5 text-[13px] font-medium ${index === current ? 'border-b-[var(--accent-text)] text-app-text' : 'border-b-transparent text-app-text-muted hover:text-app-text'}`}
          >
            {String(tab.props.label ?? `Tab ${index + 1}`)}
          </button>
        ))}
      </div>
      <div role="tabpanel">
        <NodeList nodes={tabs[current].props.children} />
      </div>
    </div>
  )
}

/** Several sections of which one is open at a time; the first starts open unless a section asks (open: true). */
function Accordion({ props }: ComponentProps) {
  const items = (Array.isArray(props.items) ? props.items : []).filter(isNode)
  const first = items.findIndex((item) => item.props.open === true)
  const [open, setOpen] = useState<number | null>(first >= 0 ? first : 0)
  if (items.length === 0) return null
  return (
    <div className="my-3 flex flex-col divide-y divide-app-border-subtle rounded-lg border border-app-border-subtle">
      {items.map((item, index) => {
        const shown = open === index
        return (
          <section key={index} className="flex flex-col">
            <button
              type="button"
              aria-expanded={shown}
              onClick={() => setOpen(shown ? null : index)}
              className="flex cursor-pointer items-center gap-1.5 border-0 bg-transparent px-3 py-2 text-left text-[14px] font-semibold text-app-text"
            >
              <span className={`text-[10px] text-app-text-muted transition-transform ${shown ? 'rotate-90' : ''}`}>{'>'}</span>
              {String(item.props.title ?? '')}
            </button>
            {shown && (
              <div className="px-3 pb-3">
                <NodeList nodes={item.props.children} />
              </div>
            )}
          </section>
        )
      })}
    </div>
  )
}

function Separator() {
  return <hr className="my-3 border-0 border-t border-app-border-subtle" />
}

export const layoutComponents: Record<string, ComponentType<ComponentProps>> = { Stack, Card, Section, Separator, Tabs, Accordion }
