import { Link } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { Sparkline } from '@/charts'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { formatNumber } from '@/lib/format'

import type { Author, BatchExport, DayCount, Destination, RunState } from './api'

export const authorName = (author: Author | null) => author?.first_name || author?.email || '–'

export function StateBadge({ enabled, disabled_reason: reason, moved_note: moved, ends_at: ends }: Pick<Destination, 'enabled' | 'disabled_reason' | 'moved_note'> & { ends_at?: BatchExport['ends_at'] }) {
  if (ends != null && Date.parse(ends) <= Date.now()) return <Badge>Ended</Badge>
  if (enabled) return <Badge tone="success">Active</Badge>
  if (moved !== null) return <Badge tone="warning">Moved, off</Badge>
  return reason === null ? <Badge>Paused</Badge> : <Badge tone="danger">Switched off</Badge>
}

const RUNS = {
  waiting: ['Waiting', 'info'],
  running: ['Running', 'info'],
  done: ['Done', 'success'],
  failed: ['Failed', 'danger'],
  cancelled: ['Cancelled', 'neutral'],
} as const
export const runLabel = (status: RunState) => RUNS[status][0]

export function RunBadge({ status }: { status: RunState }) {
  const [label, tone] = RUNS[status]
  return tone === 'neutral' ? <Badge>{label}</Badge> : <Badge tone={tone}>{label}</Badge>
}

/** What was sent on the last seven days, and the way to the numbers. */
export function LastWeek({ days = [], link, unit }: { days: DayCount[] | undefined; link: { destinationId: string } | { exportId: string }; unit: string }) {
  const teamId = useTeamId()
  const sum = (read: (day: DayCount) => number) => days.reduce((all, day) => all + read(day), 0)
  const [sent, failed] = [sum((day) => day.sent), sum((day) => day.failed)]
  const title = `${formatNumber(sent)} ${unit} sent and ${formatNumber(failed)} failed in the last 7 days`
  const content: ReactNode =
    sent + failed === 0 ? (
      <span className="text-muted">No activity</span>
    ) : (
      <span className="flex items-center gap-2">
        <Sparkline title={title} data={days.map((day) => day.sent + day.failed)} width={80} height={22} />
        {failed > 0 && <span className="text-xs text-danger">{formatNumber(failed)} failed</span>}
      </span>
    )
  return 'destinationId' in link ? (
    <Link to="/project/$teamId/destinations/$destinationId" params={{ teamId, destinationId: link.destinationId }} search={{ tab: 'metrics' }} title={title}>
      {content}
    </Link>
  ) : (
    <Link to="/project/$teamId/batch_exports/$exportId" params={{ teamId, exportId: link.exportId }} search={{ tab: 'metrics' }} title={title}>
      {content}
    </Link>
  )
}
