import { type QueryKey, useQuery } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { BotMessageSquare, Cable, MessageSquareCode } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { TimeSeriesChart, type TrendResult, type ValueFormat } from '@/charts'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable, type Sort } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { PersonName } from '@/features/persons/person-name'
import { formatCompact, formatDateTime, formatNumber, plural } from '@/lib/format'

import {
  type ErrorUse,
  type EventRow,
  eventsQuery,
  type Filters,
  type ModelUse,
  type Overview,
  overviewQuery,
  type Rows,
  type Session,
  sessionsQuery,
  type ToolUse,
  type Trace,
  tracesQuery,
  type UserUse,
} from './api'
import { formatCost, formatSeconds, formatTokens } from './format'
import type { View } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/ai')

const traceLink = (teamId: number, traceId: string, event?: string) =>
  linkOptions({ to: '/project/$teamId/ai/traces/$traceId', params: { teamId, traceId }, search: { event } })

export function AiPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const change = (next: Partial<typeof search>) =>
    void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const usual = team.test_account_filters_default_checked
  const withoutTests = search.without_tests ?? usual
  const filters: Filters = {
    date_from: search.from ?? '-7d',
    date_to: search.to ?? null,
    model: search.model,
    user: search.user,
    ...(withoutTests && { filter_test_accounts: true }),
  }
  const overview = useQuery(overviewQuery(team.id, filters))
  const view = search.view ?? 'overview'
  // A new list starts at its first page.
  const key = JSON.stringify([filters, search.errors, search.search, search.sort])
  const pick = (next: Partial<typeof search>) => change({ ...next, view: 'traces' })
  const table = { data: overview.data, error: overview.error, onRetry: () => void overview.refetch() }

  const tabs: { value: View; label: string; content: ReactNode }[] = [
    { value: 'overview', label: 'Overview', content: <OverviewTab {...table} timezone={team.timezone} onModel={(model) => change({ model })} /> },
    {
      value: 'traces',
      label: 'Traces',
      content: (
        <TracesTab
          key={key}
          teamId={team.id}
          timezone={team.timezone}
          filters={filters}
          errors={search.errors}
          search={search.search}
          sort={search.sort}
          onChange={change}
        />
      ),
    },
    {
      value: 'generations',
      label: 'Generations',
      content: <EventsTab key={key} teamId={team.id} timezone={team.timezone} filters={filters} errors={search.errors} onChange={change} />,
    },
    { value: 'sessions', label: 'Sessions', content: <SessionsTab key={key} teamId={team.id} filters={filters} onPick={(id) => pick({ search: id })} /> },
    { value: 'users', label: 'Users', content: <UsersTab {...table} teamId={team.id} onPick={(user) => pick({ user })} /> },
    { value: 'errors', label: 'Errors', content: <ErrorsTab {...table} teamId={team.id} /> },
    { value: 'tools', label: 'Tools', content: <ToolsTab {...table} /> },
    {
      value: 'feedback',
      label: 'Feedback',
      content: <EventsTab key={key} teamId={team.id} timezone={team.timezone} filters={filters} feedback onChange={change} />,
    },
  ]
  return (
    <>
      <PageHeader
        title="AI observability"
        description="What your app asks AI models, what they answer, and what it costs."
        actions={
          <>
            <LinkButton to="/project/$teamId/ai/prompts" params={{ teamId: team.id }} icon={<MessageSquareCode size={14} aria-hidden />}>
              Prompts
            </LinkButton>
            <LinkButton to="/project/$teamId/ai/mcp" params={{ teamId: team.id }} icon={<Cable size={14} aria-hidden />}>
              Connect an assistant
            </LinkButton>
          </>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <DateRangePicker
          value={{ date_from: filters.date_from, date_to: filters.date_to }}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? 'all', to: date_to ?? undefined })}
        />
        <Switch label="Leave out internal and test users" checked={withoutTests} onChange={(on) => change({ without_tests: on === usual ? undefined : on })} />
        {search.model !== undefined && (
          <Button onClick={() => change({ model: undefined })}>Model: {search.model} ✕</Button>
        )}
        {search.user !== undefined && <Button onClick={() => change({ user: undefined })}>User: <PersonName teamId={team.id} distinctId={search.user} /> ✕</Button>}
      </div>
      <Tabs label="Views" tabs={tabs} value={view} onChange={(next) => change({ view: next === 'overview' ? undefined : next })} />
    </>
  )
}

function NoEvents() {
  return (
    <EmptyState icon={<BotMessageSquare size={20} aria-hidden />} title="No AI calls in this time">
      Wrap your OpenAI, Anthropic, Gemini or Vercel AI client with PostHog&apos;s AI SDK, or send OpenTelemetry spans to{' '}
      <code className="font-mono text-xs">/i/v0/ai/otel</code> with the project token.
    </EmptyState>
  )
}

interface FromOverview {
  data: Overview | undefined
  error: Error | null
  onRetry: () => void
}

/** Every day between the first and the last, as a chart needs them. */
function daysBetween(days: Overview['days']): string[] {
  const [first, last] = [days[0]?.day, days.at(-1)?.day]
  if (first === undefined || last === undefined) return []
  const all: string[] = []
  for (let time = Date.parse(first); time <= Date.parse(last) && all.length < 2000; time += 86_400_000) {
    all.push(new Date(time).toISOString().slice(0, 10))
  }
  return all
}

const DOLLARS: ValueFormat = { kind: 'currency', currency: 'USD' }

function OverviewTab({ data, error, onRetry, timezone, onModel }: FromOverview & { timezone: string; onModel: (model: string) => void }) {
  if (error) return <ErrorState error={error} onRetry={onRetry} />
  if (data?.days.length === 0) return <Panel><NoEvents /></Panel>
  const days = data ? daysBetween(data.days) : []
  const byDay = new Map(data?.days.map((day) => [day.day, day]))
  type Day = Overview['days'][number]
  const line = (label: string, order: number, read: (day: Day) => number | null, missing: number | null = 0): TrendResult => {
    const values = days.map((day) => {
      const found = byDay.get(day)
      return found ? read(found) : missing
    })
    return { label, order, days, data: values, count: values.reduce<number>((sum, value) => sum + (value ?? 0), 0) }
  }
  const charts: { title: string; results: TrendResult[]; format?: ValueFormat; stacked?: boolean }[] = [
    { title: 'Cost', results: [line('Cost', 0, (day) => day.cost)], format: DOLLARS },
    {
      title: 'Tokens',
      results: [line('Input', 0, (day) => day.input_tokens), line('Output', 1, (day) => day.output_tokens)],
      format: { kind: 'short' },
      stacked: true,
    },
    { title: 'Latency, 95th percentile', results: [line('Latency', 0, (day) => day.latency_p95, null)], format: { kind: 'duration' } },
    {
      title: 'Calls and errors',
      results: [line('Calls', 0, (day) => day.generations), line('Errors', 1, (day) => day.errors)],
    },
  ]
  return (
    <div className="flex flex-col gap-4">
      <Totals data={data} />
      {data && data.totals.without_cost > 0 && (
        <Banner>
          {plural(data.totals.without_cost, 'call')} went to models without a known price, so their cost is missing. Send{' '}
          <code className="font-mono text-xs">$ai_input_token_price</code> and{' '}
          <code className="font-mono text-xs">$ai_output_token_price</code> with them.
        </Banner>
      )}
      <div className="grid gap-4 lg:grid-cols-2">
        {charts.map(({ title, results, format, stacked }) => (
          <Panel key={title} title={title}>
            {data ? (
              <TimeSeriesChart
                title={title}
                results={results}
                interval="day"
                timezone={timezone}
                height={200}
                display={title === 'Tokens' ? 'bar' : 'line'}
                {...(format && { format })}
                {...(stacked && { stacked })}
              />
            ) : (
              <Skeleton className="h-50" />
            )}
          </Panel>
        ))}
      </div>
      <Panel title="Models" flush>
        <DataTable
          label="Models"
          columns={modelColumns(onModel)}
          rows={data?.models}
          rowKey={(row) => `${row.model} ${row.provider}`}
          defaultSort={{ column: 'cost', descending: true }}
        />
      </Panel>
    </div>
  )
}

function Totals({ data }: { data: Overview | undefined }) {
  const totals = data?.totals
  const items: [label: string, value: string | undefined, more?: string | undefined][] = [
    ['Cost', totals && formatCost(totals.cost)],
    ['Calls', totals && formatNumber(totals.generations), totals && plural(totals.traces, 'trace')],
    ['Tokens', totals && formatTokens(totals.input_tokens + totals.output_tokens), totals && `${formatTokens(totals.output_tokens)} output`],
    ['Average latency', totals && formatSeconds(totals.latency_avg), totals && `95%: ${formatSeconds(totals.latency_p95)}`],
    ['Errors', totals && formatNumber(totals.errors)],
    ['Users', totals && formatNumber(totals.users)],
  ]
  return (
    <dl className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-6">
      {items.map(([label, value, more]) => (
        <div key={label} className="rounded-lg border border-line bg-surface px-4 py-3">
          <dt className="text-muted">{label}</dt>
          <dd>
            <span className="block text-xl font-semibold tabular-nums">{value ?? <Skeleton className="my-1 h-5 w-16" />}</span>
            <span className="block min-h-4 text-xs text-muted">{more}</span>
          </dd>
        </div>
      ))}
    </dl>
  )
}

const right = 'right' as const

function modelColumns(onModel: (model: string) => void): Column<ModelUse>[] {
  return [
    {
      id: 'model',
      header: 'Model',
      cell: (row) =>
        row.model === '' ? (
          <span className="text-muted">Not known</span>
        ) : (
          <button type="button" className="rounded-sm text-left font-medium text-accent hover:underline" onClick={() => onModel(row.model)}>
            {row.model}
          </button>
        ),
      sortValue: (row) => row.model,
    },
    { id: 'provider', header: 'Provider', belowOnPhone: true, cell: (row) => row.provider, sortValue: (row) => row.provider },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'calls', header: 'Calls', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.generations), sortValue: (row) => row.generations },
    { id: 'input', header: 'Input tokens', align: right, belowOnPhone: true, cell: (row) => formatTokens(row.input_tokens), sortValue: (row) => row.input_tokens },
    { id: 'output', header: 'Output tokens', align: right, belowOnPhone: true, cell: (row) => formatTokens(row.output_tokens), sortValue: (row) => row.output_tokens },
    { id: 'latency', header: 'Latency (95%)', align: right, belowOnPhone: true, cell: (row) => formatSeconds(row.latency_p95), sortValue: (row) => row.latency_p95 },
    { id: 'errors', header: 'Errors', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.errors), sortValue: (row) => row.errors },
  ]
}

/** Pages of a list that the server cuts by number. */
function PagedTable<Row>({
  label,
  columns,
  query,
  rowKey,
  rowLink,
  sort,
  onSortChange,
  empty = <NoEvents />,
}: {
  label: string
  columns: Column<Row>[]
  query: (offset: number) => { queryKey: QueryKey; queryFn?: unknown }
  rowKey: (row: Row) => string
  rowLink?: (row: Row) => ReturnType<typeof traceLink>
  sort?: Sort
  onSortChange?: (sort: Sort) => void
  empty?: ReactNode
}) {
  const [offset, setOffset] = useState(0)
  const list = useQuery(query(offset) as Parameters<typeof useQuery<Rows<Row>>>[0])
  const page = list.data
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={label}
        columns={columns}
        rows={page?.results}
        rowKey={rowKey}
        error={list.error}
        onRetry={() => void list.refetch()}
        empty={empty}
        {...(rowLink && { rowLink })}
        {...(sort && onSortChange && { sort, onSortChange })}
      />
      {(offset > 0 || page?.has_more) && (
        <div className="flex items-center justify-end gap-2 border-t border-line px-3 py-2">
          <Button size="sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - 100))}>
            Previous
          </Button>
          <Button size="sm" disabled={!page?.has_more} onClick={() => setOffset(offset + 100)}>
            Next
          </Button>
        </div>
      )}
    </div>
  )
}

type Change = (next: { errors?: boolean | undefined; search?: string | undefined; sort?: 'started' | 'cost' | 'latency' | 'tokens' | undefined }) => void

function OnlyErrors({ errors, onChange }: { errors: boolean | undefined; onChange: Change }) {
  return (
    <Switch label="Only with errors" checked={errors ?? false} onChange={(on) => onChange({ errors: on || undefined })} />
  )
}

function TracesTab({
  teamId,
  timezone,
  filters,
  errors,
  search,
  sort = 'started',
  onChange,
}: {
  teamId: number
  timezone: string
  filters: Filters
  errors: boolean | undefined
  search: string | undefined
  sort?: 'started' | 'cost' | 'latency' | 'tokens' | undefined
  onChange: Change
}) {
  const [text, setText] = useState(search ?? '')
  const sortable = (row: Trace) => row.started_at
  const columns: Column<Trace>[] = [
    {
      id: 'name',
      header: 'Trace',
      cell: (row) => (
        <span className="font-medium wrap-anywhere">
          {row.name || row.id} {row.errors > 0 && <Badge tone="danger">{plural(row.errors, 'error')}</Badge>}
        </span>
      ),
    },
    { id: 'user', header: 'User', belowOnPhone: true, cell: (row) => <PersonName teamId={teamId} distinctId={row.distinct_id} /> },
    { id: 'models', header: 'Models', belowOnPhone: true, cell: (row) => row.models.join(', ') },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'tokens', header: 'Tokens', align: right, belowOnPhone: true, cell: (row) => formatCompact(row.input_tokens + row.output_tokens), sortValue: (row) => row.input_tokens + row.output_tokens },
    { id: 'latency', header: 'Latency', align: right, belowOnPhone: true, cell: (row) => formatSeconds(row.latency), sortValue: (row) => row.latency },
    { id: 'started', header: `Started (${timezone})`, belowOnPhone: true, cell: (row) => <span className="tabular-nums">{formatDateTime(row.started_at, timezone)}</span>, sortValue: sortable },
  ]
  return (
    <>
      <form
        className="mb-3 flex flex-wrap items-center gap-3"
        onSubmit={(event) => {
          event.preventDefault()
          onChange({ search: text.trim() || undefined })
        }}
      >
        <div className="w-full sm:w-72">
          <Input aria-label="Search traces" placeholder="Part of the name, or an id" value={text} onValueChange={setText} />
        </div>
        <Button type="submit">Search</Button>
        <OnlyErrors errors={errors} onChange={onChange} />
      </form>
      <PagedTable
        label="Traces"
        columns={columns}
        query={(offset) => tracesQuery(teamId, { ...filters, errors, search, sort, offset })}
        rowKey={(row) => row.id}
        rowLink={(row) => traceLink(teamId, row.id)}
        sort={{ column: sort, descending: true }}
        // The server has the largest first only.
        onSortChange={({ column }) => onChange({ sort: column as 'cost' })}
      />
    </>
  )
}

function EventsTab({
  teamId,
  timezone,
  filters,
  errors,
  feedback = false,
  onChange,
}: {
  teamId: number
  timezone: string
  filters: Filters
  errors?: boolean | undefined
  feedback?: boolean
  onChange: Change
}) {
  const time: Column<EventRow> = {
    id: 'time',
    header: `Time (${timezone})`,
    belowOnPhone: true,
    cell: (row) => <span className="tabular-nums">{formatDateTime(row.timestamp, timezone)}</span>,
  }
  const user: Column<EventRow> = {
    id: 'user',
    header: 'User',
    belowOnPhone: true,
    cell: (row) => <PersonName teamId={teamId} distinctId={row.distinct_id} />,
  }
  const columns: Column<EventRow>[] = feedback
    ? [{ id: 'text', header: 'Feedback', cell: (row) => <span className="wrap-anywhere">{row.text || 'Without a text'}</span> }, user, time]
    : [
        {
          id: 'model',
          header: 'Model',
          cell: (row) => (
            <span className="font-medium wrap-anywhere">
              {row.model || row.name || 'Not known'} {row.is_error && <Badge tone="danger">Error</Badge>}
            </span>
          ),
        },
        user,
        { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost) },
        { id: 'input', header: 'Input tokens', align: right, belowOnPhone: true, cell: (row) => formatTokens(row.input_tokens) },
        { id: 'output', header: 'Output tokens', align: right, belowOnPhone: true, cell: (row) => formatTokens(row.output_tokens) },
        { id: 'latency', header: 'Latency', align: right, belowOnPhone: true, cell: (row) => formatSeconds(row.latency) },
        time,
      ]
  return (
    <>
      {!feedback && (
        <div className="mb-3">
          <OnlyErrors errors={errors} onChange={onChange} />
        </div>
      )}
      <PagedTable
        label={feedback ? 'Feedback' : 'Generations'}
        {...(feedback && { empty: <EmptyState title="No feedback in this time">It comes from events with the name <code className="font-mono text-xs">$ai_feedback</code>.</EmptyState> })}
        columns={columns}
        query={(offset) => eventsQuery(teamId, { ...filters, offset, ...(feedback ? { event: '$ai_feedback' } : { errors }) })}
        rowKey={(row) => row.uuid}
        rowLink={(row) => traceLink(teamId, row.trace_id || 'none', feedback ? undefined : row.uuid)}
      />
    </>
  )
}

function SessionsTab({ teamId, filters, onPick }: { teamId: number; filters: Filters; onPick: (id: string) => void }) {
  const columns: Column<Session>[] = [
    { id: 'id', header: 'Session', cell: (row) => <PickButton onClick={() => onPick(row.id)}><span className="font-mono text-xs">{row.id}</span></PickButton> },
    { id: 'user', header: 'User', belowOnPhone: true, cell: (row) => <PersonName teamId={teamId} distinctId={row.distinct_id} /> },
    { id: 'traces', header: 'Traces', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.traces) },
    { id: 'calls', header: 'Calls', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.generations) },
    { id: 'errors', header: 'Errors', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.errors) },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost) },
    { id: 'seen', header: 'Last seen', belowOnPhone: true, cell: (row) => <TimeAgo value={row.last_seen} /> },
  ]
  return <PagedTable label="Sessions" columns={columns} query={(offset) => sessionsQuery(teamId, { ...filters, offset })} rowKey={(row) => row.id} empty={<EmptyState title="No sessions in this time">Calls belong to one when they have the property <code className="font-mono text-xs">$ai_session_id</code>.</EmptyState>} />
}

function PickButton({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="rounded-sm text-left text-accent wrap-anywhere hover:underline">
      {children}
    </button>
  )
}

function UsersTab({ data, error, onRetry, teamId, onPick }: FromOverview & { teamId: number; onPick: (user: string) => void }) {
  const columns: Column<UserUse>[] = [
    { id: 'user', header: 'User', cell: (row) => <PickButton onClick={() => onPick(row.distinct_id)}><PersonName teamId={teamId} distinctId={row.distinct_id} /></PickButton>, sortValue: (row) => row.distinct_id },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'traces', header: 'Traces', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.traces), sortValue: (row) => row.traces },
    { id: 'calls', header: 'Calls', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.generations), sortValue: (row) => row.generations },
    { id: 'errors', header: 'Errors', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.errors), sortValue: (row) => row.errors },
    { id: 'seen', header: 'Last seen', belowOnPhone: true, cell: (row) => <TimeAgo value={row.last_seen} />, sortValue: (row) => row.last_seen },
  ]
  return (
    <Panel title="The 100 users with the highest cost" flush>
      <DataTable label="Users" columns={columns} rows={data?.users} rowKey={(row) => row.distinct_id} error={error} onRetry={onRetry} empty={<NoEvents />} defaultSort={{ column: 'cost', descending: true }} />
    </Panel>
  )
}

function ErrorsTab({ data, error, onRetry, teamId }: FromOverview & { teamId: number }) {
  const columns: Column<ErrorUse>[] = [
    { id: 'message', header: 'Error', cell: (row) => <span className="font-mono text-xs wrap-anywhere">{row.message}</span> },
    { id: 'count', header: 'Times', align: right, cell: (row) => formatNumber(row.count), sortValue: (row) => row.count },
    { id: 'seen', header: 'Last seen', belowOnPhone: true, cell: (row) => <TimeAgo value={row.last_seen} />, sortValue: (row) => row.last_seen },
  ]
  return (
    <Panel title="Errors" description="The same error with other ids and numbers counts as one. A row opens a trace that has it." flush>
      <DataTable
        label="Errors"
        columns={columns}
        rows={data?.errors}
        rowKey={(row) => row.message}
        error={error}
        onRetry={onRetry}
        rowLink={(row) => traceLink(teamId, row.trace_id || 'none')}
        empty={<EmptyState title="No errors in this time" />}
        defaultSort={{ column: 'count', descending: true }}
      />
    </Panel>
  )
}

function ToolsTab({ data, error, onRetry }: FromOverview) {
  const columns: Column<ToolUse>[] = [
    { id: 'tool', header: 'Tool', cell: (row) => <span className="font-mono text-xs wrap-anywhere">{row.tool}</span>, sortValue: (row) => row.tool },
    { id: 'calls', header: 'Calls', align: right, cell: (row) => formatNumber(row.calls), sortValue: (row) => row.calls },
    { id: 'traces', header: 'Traces', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.traces), sortValue: (row) => row.traces },
    { id: 'users', header: 'Users', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.users), sortValue: (row) => row.users },
    { id: 'seen', header: 'Last used', belowOnPhone: true, cell: (row) => <TimeAgo value={row.last_seen} />, sortValue: (row) => row.last_seen },
  ]
  return (
    <Panel title="Tools that models asked for" flush>
      <DataTable label="Tools" columns={columns} rows={data?.tools} rowKey={(row) => row.tool} error={error} onRetry={onRetry} empty={<EmptyState title="No tool was called in this time" />} defaultSort={{ column: 'calls', descending: true }} />
    </Panel>
  )
}
