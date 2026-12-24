import { type ReactNode, useState } from 'react'

import { DateRangePicker } from '@/components/date-range-picker'
import { Dialog } from '@/components/dialog'
import { FilterBar } from '@/components/filter-bar'

import type { TileTable } from './exports'
import { rangeOf } from './search'
import { CopyTable, InsightLink } from './tile'
import { useWebState } from './use-search'

interface LargeViewProps {
  title: string
  /** A report is about one page, which stays. */
  withFilters?: boolean
  /** The same question in the editor of insights. */
  insight?: string | undefined
  onClose: () => void
  children: (onTable: (table: TileTable | null) => void) => ReactNode
}

/** One tile over the page, with everything in it. Its dates and filters are those of the page. */
export function LargeView({ title, withFilters = true, insight, onClose, children }: LargeViewProps) {
  const { search, change } = useWebState()
  const [table, setTable] = useState<TileTable | null>(null)
  return (
    <Dialog open size="xl" title={title} onOpenChange={(next) => !next && onClose()}>
      <div className="@container flex flex-col gap-4">
        <div className="flex flex-wrap items-start gap-2">
          {withFilters && (
            <FilterBar
              groups={['event_properties', 'session_properties', 'person_properties', 'cohorts']}
              filters={search.filters ?? []}
              eventNames={['$pageview']}
              onChange={(next) => change({ filters: next.length > 0 ? next : undefined })}
            />
          )}
          <DateRangePicker
            value={rangeOf(search)}
            onChange={({ date_from, date_to }) => change({ from: date_from ?? undefined, to: date_to ?? undefined })}
          />
          <span className="ml-auto">
            <CopyTable title={title} table={table} />
          </span>
        </div>
        <div className="min-w-0 rounded-md border border-line bg-surface">{children(setTable)}</div>
        {insight !== undefined && (
          <div className="flex justify-end">
            <InsightLink href={insight} />
          </div>
        )}
      </div>
    </Dialog>
  )
}
