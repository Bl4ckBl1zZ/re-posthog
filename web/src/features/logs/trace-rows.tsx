import { useVirtualizer } from '@tanstack/react-virtual'
import { ChevronDown, ChevronRight } from 'lucide-react'
import { useEffect, useRef } from 'react'

import { IconButton } from '@/components/button'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

const SERVICES = [
  'light-dark(#257de0, #338ced)',
  'light-dark(#6a4ce2, #9887ef)',
  'light-dark(#00875f, #2cbf91)',
  'light-dark(#c25e00, #f08a3e)',
  'light-dark(#b0418a, #ee7fac)',
  'light-dark(#00808f, #3cb8c8)',
  'light-dark(#7a6a00, #cdb93a)',
  'light-dark(#5c6670, #a3adb8)',
]
/** Each service of a trace has its colour, by the order in which they come. */
export const colourOf = (services: readonly string[], service: string) => SERVICES[Math.max(0, services.indexOf(service)) % SERVICES.length]!

export function Dot({ colour }: { colour: string }) {
  return <span aria-hidden className="inline-block size-2 shrink-0 rounded-full" style={{ background: colour }} />
}

export interface BarRow {
  key: string
  name: string
  service: string
  depth: number
  below: number
  isFailed: boolean
  /** Shares of the whole width. */
  from: number
  width: number
  text: string
}

const ROW_HEIGHT = 32
const SHARES = [0, 0.25, 0.5, 0.75, 1]

/** Rows of a tree with a bar each: the spans of a trace, or its calls added up. */
export function BarRows({
  label,
  rows,
  services,
  closed,
  onToggle,
  selected,
  marked,
  onSelect,
  tick,
}: {
  label: string
  rows: readonly BarRow[]
  services: readonly string[]
  closed: ReadonlySet<string>
  onToggle: (key: string) => void
  selected: string | null
  /** Keys of rows that stand out, as they are of one operation. */
  marked: ReadonlySet<string>
  onSelect: (key: string) => void
  /** What stands above the bars at a share of the width. */
  tick: (share: number) => string
}) {
  const scroller = useRef<HTMLDivElement>(null)
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 20,
    initialRect: { width: 1000, height: 600 },
  })
  const index = rows.findIndex(({ key }) => key === selected)
  useEffect(() => {
    if (index >= 0) virtual.scrollToIndex(index, { align: 'auto' })
    // Only when another one is chosen, not when somebody scrolls.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [index])
  const columns = 'grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-2 px-2'
  return (
    <div className="flex min-h-0 flex-1 flex-col rounded-lg border border-line bg-surface max-md:max-h-[45dvh]">
      <div aria-hidden className={cx(columns, 'h-7 shrink-0 items-center border-b border-line text-xs text-muted')}>
        <span>Operation</span>
        <span className="flex justify-between tabular-nums">
          {SHARES.map((share) => (
            <span key={share}>{tick(share)}</span>
          ))}
        </span>
      </div>
      <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto">
        <ul aria-label={label} className="relative" style={{ height: virtual.getTotalSize() }}>
          {virtual.getVirtualItems().map(({ index: at, start }) => {
            const row = rows[at]!
            const isClosed = closed.has(row.key)
            return (
              <li
                key={row.key}
                className={cx(
                  columns,
                  'absolute inset-x-0 items-center border-b border-line hover:bg-sunken',
                  marked.has(row.key) && 'bg-warning-soft',
                  row.key === selected && 'bg-accent-soft',
                )}
                style={{ top: start, height: ROW_HEIGHT }}
              >
                <span className="flex min-w-0 items-center gap-1" style={{ paddingLeft: `${Math.min(row.depth, 20) * 0.75}rem` }}>
                  {row.below > 0 ? (
                    <IconButton
                      size="sm"
                      label={`${isClosed ? 'Show' : 'Hide'} ${plural(row.below, 'span')} below ${row.name}`}
                      aria-expanded={!isClosed}
                      icon={isClosed ? <ChevronRight size={14} aria-hidden /> : <ChevronDown size={14} aria-hidden />}
                      onClick={() => onToggle(row.key)}
                    />
                  ) : (
                    <span className="w-7 shrink-0" />
                  )}
                  <button
                    type="button"
                    aria-pressed={row.key === selected}
                    onClick={() => onSelect(row.key)}
                    className="flex min-w-0 flex-1 items-center gap-1.5 self-stretch rounded-sm text-left"
                  >
                    <Dot colour={colourOf(services, row.service)} />
                    <span className={cx('truncate font-medium', row.isFailed && 'text-danger')}>{row.name}</span>
                    <span className="truncate text-xs text-muted">
                      {row.service}
                      {row.isFailed && ' · failed'}
                    </span>
                  </button>
                </span>
                {/* The name at the left does the same for the keyboard. */}
                <span className="relative flex h-full cursor-pointer items-center" onClick={() => onSelect(row.key)}>
                  <span
                    aria-hidden
                    className="absolute h-3 rounded-sm"
                    style={{
                      left: `${Math.min(row.from * 100, 99.7)}%`,
                      width: `${Math.max(row.width * 100, 0.3)}%`,
                      maxWidth: '100%',
                      background: row.isFailed ? 'var(--color-danger)' : colourOf(services, row.service),
                    }}
                  />
                  <span className="relative ml-auto rounded-sm bg-surface px-1 text-xs tabular-nums">{row.text}</span>
                </span>
              </li>
            )
          })}
        </ul>
      </div>
    </div>
  )
}
