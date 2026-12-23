import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { Waypoints, X } from 'lucide-react'
import { useMemo } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { DateRangePicker } from '@/components/date-range-picker'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import type { DateRange } from '@/lib/date-range'
import { formatNumber } from '@/lib/format'

import { hasSpansQuery, type Span, spanServicesQuery, traceBarsQuery, type TracesFilter, tracesQuery } from './api'
import { VolumeChart } from './chart'
import { AttributeFilters } from './filters'
import { formatLogTime, formatNanos } from './format'
import { Install } from './install'

const route = getRouteApi('/signed-in/project/$teamId/traces')
const STATUS = ['ok', 'error'] as const

export function TracesPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const change = (next: Partial<typeof search>) => void navigate({ search: { ...search, ...next }, replace: true })
  const dateRange = useMemo<DateRange>(
    () => ({ date_from: search.from ?? '-1h', date_to: search.to ?? null }),
    [search.from, search.to],
  )
  const shared = useMemo<TracesFilter>(
    () => ({
      dateRange,
      // Of any span in the trace, and not only of its root.
      ...((search.errors || search.filters?.length || search.session || search.services?.length) && { rootSpans: false }),
      ...(search.errors && { statusCodes: [2] }),
      ...(search.services?.length && { serviceNames: search.services }),
      ...(search.filters?.length && { filterGroup: search.filters }),
      ...(search.session && { sessionId: search.session }),
    }),
    [dateRange, search],
  )
  const list = useInfiniteQuery(tracesQuery(team.id, { ...shared, orderBy: search.order ?? 'timestamp' }))
  const bars = useQuery(traceBarsQuery(team.id, shared))
  const services = useQuery(spanServicesQuery(team.id, dateRange))
  const any = useQuery(hasSpansQuery(team.id))
  const rows = list.data?.pages.flatMap(({ results }) => results)

  if (any.data?.hasSpans === false && rows?.length === 0) {
    return (
      <>
        <PageHeader title="Traces" description="What each request did and how long it took, sent with OpenTelemetry." />
        <Install product="traces" />
      </>
    )
  }
  const columns: Column<Span>[] = [
    { id: 'name', header: 'Trace', cell: (span) => <span className="font-medium wrap-anywhere">{span.name}</span> },
    { id: 'service', header: 'Service', belowOnPhone: true, cell: (span) => span.service_name },
    {
      id: 'time',
      header: `Start (${team.timezone})`,
      belowOnPhone: true,
      cell: (span) => <span className="tabular-nums">{formatLogTime(span.timestamp, team.timezone)}</span>,
    },
    {
      id: 'spans',
      header: 'Spans',
      align: 'right',
      belowOnPhone: true,
      cell: (span) => (
        <span className="inline-flex items-center gap-2">
          {!!span.trace_error_count && <Badge tone="danger">{`${formatNumber(span.trace_error_count)} failed`}</Badge>}
          {formatNumber(span.trace_span_count ?? 1)}
        </span>
      ),
    },
    {
      id: 'duration',
      header: 'Duration',
      align: 'right',
      cell: (span) => <span className="tabular-nums">{formatNanos(Math.max(span.duration_nano, span.trace_duration))}</span>,
    },
  ]
  return (
    <>
      <PageHeader title="Traces" description="What each request did and how long it took, sent with OpenTelemetry." />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <DateRangePicker
          value={dateRange}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? undefined, to: date_to ?? undefined })}
        />
        <div className="w-full sm:w-56">
          <MultiCombobox
            aria-label="Services"
            placeholder="All services"
            options={(services.data?.results ?? []).map(({ name }) => ({ value: name, label: name }))}
            values={search.services ?? []}
            onChange={(values) => change({ services: values.length > 0 ? values : undefined })}
            allowCustom
          />
        </div>
        <Select
          inline
          aria-label="Status"
          options={[
            { value: 'all', label: 'All traces' },
            { value: 'errors', label: 'With errors' },
          ]}
          value={search.errors ? 'errors' : 'all'}
          onChange={(value) => change({ errors: value === 'errors' || undefined })}
        />
        <Select
          inline
          aria-label="Order"
          options={[
            { value: 'timestamp', label: 'Latest first' },
            { value: 'duration', label: 'Slowest first' },
          ]}
          value={search.order ?? 'timestamp'}
          onChange={(order) => change({ order: order === 'timestamp' ? undefined : order })}
        />
        <AttributeFilters
          product="traces"
          dateRange={dateRange}
          filters={search.filters ?? []}
          onChange={(filters) => change({ filters: filters.length > 0 ? filters : undefined })}
        />
        {search.session && (
          <span className="inline-flex h-8 max-w-full items-center gap-1 rounded-md bg-accent-soft pl-2 text-accent">
            <span className="truncate">Session {search.session}</span>
            <IconButton
              label={`Remove session ${search.session}`}
              icon={<X size={14} aria-hidden />}
              onClick={() => change({ session: undefined })}
            />
          </span>
        )}
      </div>
      <div className="mb-3">
        <Panel>
          {bars.error ? (
            <ErrorState error={bars.error} onRetry={() => void bars.refetch()} />
          ) : bars.data ? (
            <VolumeChart
              title="Traces over time"
              bars={bars.data.results}
              by="status"
              order={STATUS}
              timezone={team.timezone}
              loading={bars.isPlaceholderData}
            />
          ) : (
            <Skeleton className="h-36" />
          )}
        </Panel>
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Traces"
          columns={columns}
          rows={rows}
          rowKey={(span) => span.uuid}
          rowLink={(span) =>
            linkOptions({
              to: '/project/$teamId/traces/$traceId',
              params: { teamId: team.id, traceId: span.trace_id },
            })
          }
          error={list.isFetchNextPageError ? null : list.error}
          onRetry={() => void list.refetch()}
          more={{
            hasMore: list.hasNextPage,
            isLoading: list.isFetchingNextPage,
            error: list.isFetchNextPageError ? list.error : null,
            load: () => void list.fetchNextPage(),
          }}
          empty={
            <EmptyState icon={<Waypoints size={20} aria-hidden />} title="No traces match">
              Choose a longer time or fewer filters.
            </EmptyState>
          }
        />
      </div>
    </>
  )
}
