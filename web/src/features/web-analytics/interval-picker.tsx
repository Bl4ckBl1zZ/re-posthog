import { Select } from '@/components/select'

import { chartInterval, fitsInterval } from './api'
import { type ChartInterval, INTERVALS, rangeOf } from './search'
import { useWebState } from './use-search'

const INTERVAL_LABELS: Record<ChartInterval, string> = { hour: 'hour', day: 'day', week: 'week', month: 'month' }

/** Of all charts of the page. */
export function IntervalPicker() {
  const { search, change } = useWebState()
  const range = rangeOf(search)
  return (
    <span className="flex items-center gap-2 text-muted">
      <span aria-hidden>Group by</span>
      <Select
        inline
        aria-label="Group by"
        options={INTERVALS.filter((interval) => fitsInterval(interval, range)).map((value) => ({ value, label: INTERVAL_LABELS[value] }))}
        value={chartInterval(search)}
        onChange={(interval) => change({ interval })}
      />
    </span>
  )
}
