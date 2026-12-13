import type { ReactNode } from 'react'
import { Chip, DataServer, Computer } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import type { Gpu, Machine } from './localTypes'
import { formatBytes } from './localUtils'

/** A thin bar: how much of something is used. It turns amber when it is nearly full. */
export function Meter({ percent }: { percent: number }) {
  const value = Math.max(0, Math.min(100, percent))
  const hot = value >= 85
  return (
    <div className="h-1.5 overflow-hidden rounded-full bg-[var(--border-soft)]">
      <div
        className="h-full rounded-full transition-[width] duration-500"
        style={{ width: `${value}%`, background: hot ? 'var(--accent-danger)' : 'linear-gradient(90deg, color-mix(in srgb, var(--accent-primary) 70%, transparent), var(--accent-primary))' }}
      />
    </div>
  )
}

function Tile({ icon, label, value, caption, details, children }: { icon: ReactNode; label: string; value: ReactNode; caption?: ReactNode; details?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-3 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="flex items-center gap-2.5">
        <span className="flex size-8 shrink-0 items-center justify-center rounded-xl bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]">{icon}</span>
        <span className="text-[11px] font-semibold uppercase tracking-[0.08em] text-[var(--text-muted)]">{label}</span>
      </div>
      <div className="min-w-0">
        <div className="truncate text-[22px] font-semibold leading-tight text-[var(--text-primary)]">{value}</div>
        {caption && <div className="mt-0.5 truncate text-[12px] text-[var(--text-muted)]">{caption}</div>}
        {details && <div className="mt-0.5 truncate text-[11px] text-[var(--text-faint)]">{details}</div>}
      </div>
      {children}
    </div>
  )
}

/** What this machine can run: the graphics card (the fastest place for a model), the memory, and the disk the models go to. */
export function HardwareStrip({ machine, gpus }: { machine: Machine | null; gpus: Gpu[] }) {
  const { t } = useTranslation('config')
  const card = gpus.find((g) => g.vram_total) ?? gpus[0]
  const usedPercent = (total: number | null | undefined, free: number | null | undefined) => (total && free != null ? ((total - free) / total) * 100 : 0)

  return (
    <div className="grid gap-3 md:grid-cols-3">
      <Tile
        icon={<Chip theme="filled" size={18} fill="currentColor" />}
        label={t('local.hardware.gpu')}
        value={card ? (card.vram_total ? formatBytes(card.vram_total) : card.name) : t('local.hardware.noGpu')}
        caption={card ? (card.vram_total ? card.name : t('local.hardware.gpuUnknown')) : t('local.hardware.noGpuHint')}
        details={card ? [card.cuda && t('local.hardware.cuda', { version: card.cuda }), card.compute && t('local.hardware.compute', { version: card.compute }), card.driver && t('local.hardware.driver', { version: card.driver })].filter(Boolean).join(' · ') : undefined}
      >
        {card?.vram_total ? (
          <>
            <Meter percent={usedPercent(card.vram_total, card.vram_free)} />
            <div className="text-[12px] text-[var(--text-muted)]">{t('local.hardware.free', { size: formatBytes(card.vram_free) })}</div>
          </>
        ) : null}
        {gpus.length > 1 && <div className="truncate text-[11px] text-[var(--text-faint)]">{gpus.slice(1).map((g) => g.name).join(' · ')}</div>}
      </Tile>

      <Tile icon={<Computer theme="filled" size={18} fill="currentColor" />} label={t('local.hardware.ram')} value={machine ? formatBytes(machine.ram_total) : '-'}
        caption={machine?.cpu_name || t('local.hardware.ramHint')}
        details={machine && machine.cpu_threads > 0 ? (machine.cpu_cores ? t('local.hardware.cores', { cores: machine.cpu_cores, threads: machine.cpu_threads }) : t('local.hardware.threads', { threads: machine.cpu_threads })) : undefined}
      >
        <Meter percent={machine ? usedPercent(machine.ram_total, machine.ram_available) : 0} />
        <div className="text-[12px] text-[var(--text-muted)]">{t('local.hardware.free', { size: machine ? formatBytes(machine.ram_available) : '-' })}</div>
      </Tile>

      <Tile icon={<DataServer theme="filled" size={18} fill="currentColor" />} label={t('local.hardware.disk')} value={machine?.disk_free != null ? formatBytes(machine.disk_free) : '-'} caption={t('local.hardware.diskHint')} />
    </div>
  )
}
