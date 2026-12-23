import { useCurrentProject, useTeamId } from '@/app/session'
import { PlacesCredit, TimeSeriesChart } from '@/charts'
import { Panel } from '@/components/page'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { DataTable } from '@/components/table'
import { formatDateTime, formatNumber } from '@/lib/format'

import { useLiveQuery, useOnline } from './api'
import { showValue } from './breakdowns'

const RECENT = "event IN ('$pageview', '$screen') AND timestamp > now() - INTERVAL 30 MINUTE AND timestamp <= now()"
const EVERY = 30

const LISTS = [
  { title: 'Pages', breakdown: 'Page', column: 'properties.$pathname' },
  { title: 'Referrers', breakdown: 'InitialReferringDomain', column: 'properties.$referring_domain' },
  { title: 'Countries', breakdown: 'Country', column: 'properties.$geoip_country_code' },
  { title: 'Devices', breakdown: 'DeviceType', column: 'properties.$device_type' },
] as const

function TopList({ title, breakdown, column }: (typeof LISTS)[number]) {
  const teamId = useTeamId()
  const sql = `SELECT ${column} AS value, uniq(person_id) AS visitors FROM events WHERE ${RECENT}
GROUP BY value ORDER BY visitors DESC, value LIMIT 10`
  const { data, error, refetch } = useLiveQuery<[string | null, number]>(teamId, `live ${title}`, sql, EVERY)
  return (
    <Panel title={title} flush>
      <DataTable
        label={title}
        columns={[
          {
            id: 'value',
            header: title,
            cell: ([value]) => <span className="wrap-anywhere">{showValue(breakdown, value)}</span>,
          },
          { id: 'visitors', header: 'Visitors', align: 'right', cell: ([, visitors]) => formatNumber(visitors) },
        ]}
        rows={data}
        rowKey={([value]) => value ?? ''}
        error={error}
        onRetry={() => void refetch()}
        empty={<EmptyState title="Nobody in the last half hour" />}
      />
      {breakdown === 'Country' && (
        <p className="px-4 py-2 text-xs text-muted">
          <PlacesCredit />
        </p>
      )}
    </Panel>
  )
}

const minute = (time: number) => new Date(time).toISOString().replace('.000', '')

export function WebLivePage() {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const online = useOnline(teamId)
  const sql = `SELECT toStartOfMinute(timestamp) AS minute, uniq(person_id) AS visitors, count() AS views FROM events WHERE ${RECENT}
GROUP BY minute ORDER BY minute`
  const { data, error, refetch, dataUpdatedAt } = useLiveQuery<[string, number, number]>(teamId, 'live minutes', sql, EVERY)
  const end = Math.floor(dataUpdatedAt / 60_000) * 60_000
  const days = Array.from({ length: 30 }, (_, index) => minute(end - (29 - index) * 60_000))
  const byMinute = new Map(data?.map((row) => [minute(Date.parse(row[0])), row]))
  const series = (label: string, at: 1 | 2, order: number) => {
    const values = days.map((day) => byMinute.get(day)?.[at] ?? 0)
    return { label, order, days, data: values, count: values.reduce((sum, value) => sum + value, 0) }
  }
  return (
    <div className="flex flex-col gap-4">
      <Panel
        title="The last 30 minutes"
        description={
          online === undefined
            ? 'Visitors and page views in each minute.'
            : `${formatNumber(online)} online in the last 5 minutes. The page updates itself.`
        }
      >
        {error && !data ? (
          <ErrorState error={error} onRetry={() => void refetch()} />
        ) : data ? (
          <TimeSeriesChart
            title="Visitors and views by minute"
            results={[series('Visitors', 1, 0), series('Page views', 2, 1)]}
            interval="minute"
            timezone={team.timezone}
            height={240}
          />
        ) : (
          <Skeleton className="h-60 w-full" />
        )}
        {dataUpdatedAt > 0 && (
          <p className="pt-2 text-xs text-muted">Updated {formatDateTime(new Date(dataUpdatedAt), team.timezone)}</p>
        )}
      </Panel>
      <div className="grid gap-4 md:grid-cols-2">
        {LISTS.map((list) => (
          <TopList key={list.title} {...list} />
        ))}
      </div>
    </div>
  )
}
