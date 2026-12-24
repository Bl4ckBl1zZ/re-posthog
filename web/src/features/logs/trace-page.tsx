import { getRouteApi } from '@tanstack/react-router'
import { useMemo } from 'react'

import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { SceneHeader } from '@/components/scene'

import { toSearch } from './actions'
import type { AttributeActions } from './attributes'
import { columnOf } from './logs-viewer'
import { useSpanColumns } from './span-columns'
import { around, DEFAULT_RANGE } from './time-range'
import { TraceFacts, TraceView, useTrace } from './trace-view'

const route = getRouteApi('/signed-in/project/$teamId/traces/$traceId')

/** A trace as a page of its own, for links. From the list it opens in a drawer. */
export function TracePage() {
  const teamId = useTeamId()
  const { traceId } = route.useParams()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const trace = useTrace(traceId, search.ts ?? null)
  const [columns, setColumns] = useSpanColumns()
  const time = search.ts ?? trace.root?.timestamp
  const dateRange = useMemo(() => (time === undefined ? DEFAULT_RANGE : around(time, 30)), [time])
  const actions: AttributeActions = {
    product: 'traces',
    dateRange,
    onFilter: (filter) => void navigate({ to: '/project/$teamId/traces', params: { teamId }, search: { ...toSearch(dateRange), filters: [filter] } }),
    hasColumn: (type, key) => columns.some(({ id }) => id === columnOf(type, key)),
    onColumn: (type, key) => {
      const id = columnOf(type, key)
      setColumns(columns.some((column) => column.id === id) ? columns.filter((column) => column.id !== id) : [...columns, { id }])
    },
  }
  return (
    <div className="flex flex-col md:h-[calc(100dvh-2.5rem)] md:min-h-150">
      <SceneHeader
        name={trace.root?.name ?? 'Trace'}
        actions={
          <LinkButton to="/project/$teamId/traces" params={{ teamId }} search={{ trace: traceId, span: search.span, ts: time }}>
            Open in Tracing
          </LinkButton>
        }
      >
        <TraceFacts traceId={traceId} trace={trace} />
      </SceneHeader>
      <div className="mt-3 flex min-h-0 flex-1 flex-col">
        <TraceView
          key={traceId}
          trace={trace}
          selected={search.span}
          onSelect={({ span_id }) => void navigate({ search: { ...search, span: span_id }, replace: true })}
          actions={actions}
        />
      </div>
    </div>
  )
}
