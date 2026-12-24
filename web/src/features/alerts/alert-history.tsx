import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Sparkline } from '@/charts'
import { Button } from '@/components/button'
import { ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { formatNumber } from '@/lib/format'

import { type AlertCheck, alertQuery } from './api'
import { SentBadge, StateBadge } from './status'

const COLUMNS: Column<AlertCheck>[] = [
  { id: 'state', header: 'Status', cell: ({ state }) => <StateBadge state={state} /> },
  { id: 'time', header: 'Time', cell: ({ created_at }) => <TimeAgo value={created_at} /> },
  { id: 'value', header: 'Value', align: 'right', cell: ({ calculated_value }) => (calculated_value === null ? '–' : formatNumber(calculated_value)) },
  {
    id: 'targets',
    header: 'Targets notified',
    belowOnPhone: true,
    cell: (check) => (
      <div className="flex flex-col gap-1">
        {check.deliveries.length === 0 && 'No'}
        {check.deliveries.map(({ display_label, status, error }) => (
          <span key={display_label} className="flex flex-wrap items-center gap-2">
            <SentBadge status={status} />
            <span className="wrap-anywhere">{display_label}</span>
            {error && <span className="text-xs text-muted">{error}</span>}
          </span>
        ))}
        {textsOf(check).map((text) => (
          <span key={text} className="text-xs wrap-anywhere text-muted">
            {text}
          </span>
        ))}
      </div>
    ),
  },
]

const textsOf = (check: AlertCheck) => (check.error?.message ? [check.error.message] : (check.triggered_metadata?.breaches ?? []))

const FIRST = 10

/** The checks of the last days, and whom they have told. */
export function AlertHistory({ id }: { id: string }) {
  const alert = useQuery(alertQuery(useTeamId(), id))
  const [showsAll, setShowsAll] = useState(false)
  if (alert.error && !alert.data) return <ErrorState error={alert.error} onRetry={() => void alert.refetch()} />
  if (!alert.data) return <LoadingState />
  const { checks, checks_total = checks.length } = alert.data
  if (checks.length === 0) return <p className="text-muted">Not checked yet. The first check comes within a minute or two.</p>
  const values = checks.toReversed().flatMap(({ calculated_value }) => (calculated_value === null ? [] : [calculated_value]))
  return (
    <section aria-label="History" className="flex flex-col gap-3">
      {values.length > 1 && <Sparkline title="Values of the last checks" data={values} width={320} height={40} />}
      <DataTable label="History" columns={COLUMNS} rows={showsAll ? checks : checks.slice(0, FIRST)} rowKey={(check) => check.id} />
      <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
        {!showsAll && checks.length > FIRST && (
          <Button size="sm" onClick={() => setShowsAll(true)}>
            Show {checks.length - FIRST} more
          </Button>
        )}
        {checks_total > checks.length && <span>The latest {checks.length} checks. All are kept for 14 days.</span>}
      </div>
    </section>
  )
}
