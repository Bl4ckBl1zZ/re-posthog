import { useVirtualizer } from '@tanstack/react-virtual'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { Input } from '@/components/field'
import { EmptyState } from '@/components/states'
import { cx } from '@/lib/cx'

import { formatClock } from '../format'

interface LogListProps<Entry> {
  label: string
  entries: readonly Entry[]
  timeOf: (entry: Entry) => number
  /** What the search looks at. */
  textOf: (entry: Entry) => string
  row: (entry: Entry) => ReactNode
  details: (entry: Entry) => ReactNode
  time: number
  start: number
  isPlaying: boolean
  onSeek: (time: number) => void
  empty: string
  /** Next to the search. */
  filter?: ReactNode
  /** If the server searches too. */
  onSearch?: (text: string) => void
}

/** What happened, in order. It follows the player, and each entry leads to its time. */
export function LogList<Entry>(props: LogListProps<Entry>) {
  const { label, entries, timeOf, textOf, row, details, time, start, isPlaying, onSeek, empty, filter, onSearch } = props
  const [search, setSearch] = useState('')
  const [open, setOpen] = useState<Entry | null>(null)
  const change = (next: string) => {
    setSearch(next)
    onSearch?.(next)
  }
  const scroller = useRef<HTMLDivElement>(null)
  const text = search.trim().toLowerCase()
  const shown = useMemo(
    () => (text === '' ? entries : entries.filter((entry) => textOf(entry).toLowerCase().includes(text))),
    [entries, text, textOf],
  )
  const current = shown.findLastIndex((entry) => timeOf(entry) <= time)
  const virtualizer = useVirtualizer({
    count: shown.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 33,
    overscan: 10,
  })
  useEffect(() => {
    if (isPlaying && current >= 0) virtualizer.scrollToIndex(current, { align: 'center' })
  }, [virtualizer, isPlaying, current])

  return (
    <div className="flex flex-col gap-2">
      <div className="flex gap-2">
        <Input aria-label={`Search in ${label.toLowerCase()}`} placeholder="Search" value={search} onValueChange={change} />
        {filter}
      </div>
      {shown.length === 0 ? (
        <EmptyState title={text === '' ? empty : 'Nothing found'} />
      ) : (
        <div ref={scroller} role="region" aria-label={label} tabIndex={0} className="relative h-[min(56dvh,36rem)] overflow-auto">
          <ol className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((item) => {
              const entry = shown[item.index]
              if (entry === undefined) return null
              const isOpen = entry === open
              return (
                <li
                  key={item.key}
                  ref={virtualizer.measureElement}
                  data-index={item.index}
                  className={cx('absolute inset-x-0 top-0 border-b border-line', item.index === current && 'bg-accent-soft')}
                  style={{ transform: `translateY(${item.start}px)` }}
                >
                  <button
                    type="button"
                    aria-expanded={isOpen}
                    aria-current={item.index === current ? 'time' : undefined}
                    onClick={() => {
                      setOpen(isOpen ? null : entry)
                      if (!isOpen) onSeek(timeOf(entry))
                    }}
                    className="flex h-8 w-full items-center gap-2 px-2 text-left outline-offset-[-2px] hover:bg-sunken/60"
                  >
                    <span className="w-12 shrink-0 text-right text-xs text-muted tabular-nums">
                      {formatClock((timeOf(entry) - start) / 1000)}
                    </span>
                    {row(entry)}
                  </button>
                  {isOpen && <div className="px-2 pb-2">{details(entry)}</div>}
                </li>
              )
            })}
          </ol>
        </div>
      )}
    </div>
  )
}
