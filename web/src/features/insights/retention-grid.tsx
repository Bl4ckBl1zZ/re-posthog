import { useTeamId } from '@/app/session'
import { formatShare } from '@/charts'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { type ActorRow, actorTitle } from './people-api'
import { ActorName } from './persons-panel'

interface RetentionGridProps {
  /** Each person with the numbers of the periods in which they were there. */
  rows: readonly (ActorRow | [ActorRow[0], unknown])[]
  periods: readonly { label: string; count: number }[]
  /** The period that was clicked. */
  picked?: number | undefined
}

/** People of a cohort by periods, with a mark for every one in which they came back. */
export function RetentionGrid({ rows, periods, picked }: RetentionGridProps) {
  const teamId = useTeamId()
  const size = periods[0]?.count ?? 0
  return (
    <table className="w-full border-separate border-spacing-0 bg-surface text-xs" aria-label="Who came back when">
      <thead>
        <tr>
          <th scope="col" className="sticky left-0 z-2 min-w-48 border-b border-line bg-surface px-2 py-1.5 text-left font-medium">
            Person
          </th>
          {periods.map(({ label, count }, period) => (
            <th
              key={period}
              scope="col"
              {...(period === picked && { 'aria-current': true })}
              className={cx('border-b border-line px-2 py-1.5 font-medium whitespace-nowrap', period === picked && 'bg-accent-soft')}
            >
              <span className="block">{label}</span>
              <span className="block font-normal text-muted tabular-nums">
                {formatNumber(count)} ({formatShare(size > 0 ? count / size : 0)})
              </span>
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => {
          const [actor, there] = row
          const seen = new Set(Array.isArray(there) ? (there as unknown[]).map(Number) : [])
          return (
            <tr key={actor.id}>
              <th scope="row" className="sticky left-0 z-1 max-w-80 border-b border-line bg-surface px-2 py-1 text-left font-normal">
                <ActorName actor={actor} teamId={teamId} />
              </th>
              {periods.map(({ label }, period) => (
                <td
                  key={period}
                  title={`${actorTitle(actor)}, ${label}: ${seen.has(period) ? 'was there' : 'was not there'}`}
                  className={cx('border-b border-line p-0.5', period === picked && 'bg-accent-soft')}
                >
                  <span className={cx('block h-6 rounded-sm', seen.has(period) ? 'bg-accent' : 'bg-sunken')} />
                  <span className="sr-only">{seen.has(period) ? 'Yes' : 'No'}</span>
                </td>
              ))}
            </tr>
          )
        })}
      </tbody>
    </table>
  )
}
