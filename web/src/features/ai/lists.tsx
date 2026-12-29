import { linkOptions } from '@tanstack/react-router'
import { BotMessageSquare, ChartLine, Copy, Download, ListOrdered, SlidersHorizontal, UserRound, Waypoints } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import type { Pages } from '@/api/pages'
import { saveCsv } from '@/charts/core/save-rows'
import { AppLink } from '@/components/app-link'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import type { MenuEntry } from '@/components/menu'
import { Popover } from '@/components/popover'
import { EmptyState, Skeleton } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { newInsightLink } from '@/features/insights/links'
import { PersonName } from '@/features/persons/person-card'
import { copyText } from '@/lib/clipboard'
import { formatDateTime, formatNumber } from '@/lib/format'
import { useSearchText } from '@/lib/search-text'
import { isBoolean, useStored } from '@/lib/stored'

import { type ErrorUse, type EventRow, type ListFilters, type Preview, type ToolUse, type Trace, useAiList, usePreviews, type UserUse, wholeList } from './api'
import { FilterRow, OnlyErrors } from './filter-row'
import { formatCost, formatSeconds, formatTokens } from './format'
import { errorTrend, errorTrends, toolPairs, toolTrend, toolTrends } from './insights'
import type { AiState } from './state'
import { ToolOrder } from './tool-order'
import { TraceDrawer } from './trace-drawer'

const right = 'right' as const

export function NoEvents() {
  return (
    <EmptyState icon={<BotMessageSquare size={20} aria-hidden />} title="No AI calls in this time">
      Take a longer time or fewer filters. If there should be some: wrap your OpenAI, Anthropic, Gemini or Vercel AI client with PostHog&apos;s AI SDK, or
      send OpenTelemetry spans to <code className="font-mono text-xs">/i/v0/ai/otel</code> with the project token.
    </EmptyState>
  )
}

export function PickButton({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="rounded-sm text-left font-medium text-accent wrap-anywhere hover:underline">
      {children}
    </button>
  )
}

/** Opens next to the list, and still is a link that can be opened in a new tab. */
const openLink = ({ teamId, search }: AiState, trace: string, event?: string) =>
  linkOptions({ to: '/project/$teamId/ai', params: { teamId }, search: { ...search, trace, event }, replace: true })

export const shortId = (id: string) => (id.length > 14 ? `${id.slice(0, 6)}…${id.slice(-4)}` : id)
const copy = (text: string) => void copyText(text).then(() => toast.success('Copied'))

/** What was said, cut to two lines. The whole of it is in the trace. */
function Said({ text, isPending }: { text: string | undefined; isPending: boolean }) {
  if (isPending && text === undefined) return <Skeleton className="h-3 w-24" />
  if (!text) return <span className="text-muted">–</span>
  return (
    <span title={text} className="line-clamp-2 max-w-72 min-w-32 wrap-anywhere">
      {text}
    </span>
  )
}

function Tools({ tools, onPick }: { tools: string[]; onPick: (tool: string) => void }) {
  if (tools.length === 0) return <span className="text-muted">–</span>
  return (
    <span className="flex max-w-56 flex-wrap gap-1">
      {tools.slice(0, 3).map((tool) => (
        <button key={tool} type="button" onClick={() => onPick(tool)} title={`Only with ${tool}`} className="max-w-full truncate rounded-sm bg-sunken px-1.5 font-mono text-xs hover:text-accent">
          {tool}
        </button>
      ))}
      {tools.length > 3 && (
        <span className="text-xs text-muted" title={tools.slice(3).join(', ')}>
          +{tools.length - 3}
        </span>
      )}
    </span>
  )
}

/** `1.2K → 300 (∑ 1.5K)` */
const usage = (input: number | null, output: number | null) =>
  input === null && output === null ? '–' : `${formatTokens(input ?? 0)} → ${formatTokens(output ?? 0)} (∑ ${formatTokens((input ?? 0) + (output ?? 0))})`

/** All rows as a file, not only those that are loaded. */
function ExportButton<Row>({ title, columns, load }: { title: string; columns: [string, (row: Row) => unknown][]; load: () => Promise<Row[]> }) {
  const [isLoading, setLoading] = useState(false)
  const save = () => {
    setLoading(true)
    load()
      .then((rows) =>
        saveCsv(
          title,
          columns.map(([name]) => name),
          rows.map((row) => columns.map(([, read]) => read(row))),
        ),
      )
      .catch((error: unknown) => toast.error('The file could not be made', error instanceof Error ? error.message : undefined))
      .finally(() => setLoading(false))
  }
  return (
    <Button size="sm" loading={isLoading} icon={<Download size={14} aria-hidden />} onClick={save}>
      Export CSV
    </Button>
  )
}

/** Off for somebody who should not see what people said, and for lists that are read quickly. */
export const useShowSaid = () => useStored('ai-show-said', isBoolean, true)

function Options() {
  const [showSaid, setShowSaid] = useShowSaid()
  return (
    <Popover
      label="Options"
      align="end"
      trigger={
        <Button size="sm" icon={<SlidersHorizontal size={14} aria-hidden />}>
          Options
        </Button>
      }
    >
      <div className="p-3">
        <Switch label="Show input and output" hint="Loads what was said with each page of the list." checked={showSaid} onChange={setShowSaid} />
      </div>
    </Popover>
  )
}

interface ListProps<Row> {
  ai: AiState
  label: string
  columns: Column<Row>[]
  list: Pages<Row>
  rowKey: (row: Row) => string
  rowLink?: (row: Row) => ReturnType<typeof openLink>
  rowMenu?: (row: Row) => readonly MenuEntry[]
  expand?: (row: Row) => ReactNode
  selectedKey?: string | null
  columnChoice?: { key: string; defaults?: string[] }
  empty?: ReactNode
}

function List<Row>({ ai, label, columns, list, rowKey, empty = <NoEvents />, ...props }: ListProps<Row>) {
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={label}
        columns={columns}
        rows={list.rows}
        rowKey={rowKey}
        error={list.error}
        onRetry={() => void list.refetch()}
        more={list.more}
        autoLoad
        empty={empty}
        sort={ai.sort}
        onSortChange={ai.onSort}
        {...props}
      />
    </div>
  )
}

/** Name or id. */
function SearchBox({ ai: { search, change } }: { ai: AiState }) {
  const [text, setText] = useSearchText(search.search, (next) => change({ search: next }))
  return (
    <div className="w-72 max-w-full">
      <Input type="search" aria-label="Search traces" placeholder="Part of the name, or an ID" value={text} onValueChange={setText} />
    </div>
  )
}

const time = (ai: AiState, value: string) => (
  <span className="tabular-nums whitespace-nowrap" title={formatDateTime(value, ai.timezone)}>
    <TimeAgo value={value} />
  </span>
)

export function TracesTab({ ai }: { ai: AiState }) {
  const { teamId, search, change } = ai
  const [showSaid] = useShowSaid()
  const filters: ListFilters = { ...ai.sorted, search: search.search, session: search.session }
  const list = useAiList(teamId, 'traces', filters)
  const rows = list.rows ?? []
  const said = usePreviews(teamId, 'traces', rows.map(({ id }) => id), 200, showSaid)
  const text = (row: Trace): Preview | undefined => said.byId.get(row.id)
  const columns: Column<Trace>[] = [
    {
      id: 'id',
      header: 'ID',
      cell: (row) => (
        <span className="font-mono text-xs" title={row.id}>
          {shortId(row.id)}
        </span>
      ),
    },
    ...(showSaid
      ? ([
          { id: 'input', header: 'Input message', belowOnPhone: true, cell: (row) => <Said text={text(row)?.input} isPending={said.isPending} /> },
          { id: 'output', header: 'Output message', belowOnPhone: true, cell: (row) => <Said text={text(row)?.output} isPending={said.isPending} /> },
        ] satisfies Column<Trace>[])
      : []),
    { id: 'name', header: 'Trace name', belowOnPhone: true, cell: (row) => (row.name ? <span className="font-medium wrap-anywhere">{row.name}</span> : <span className="text-muted">–</span>) },
    { id: 'person', header: 'Person', belowOnPhone: true, cell: (row) => <PersonName person={{ distinctId: row.distinct_id }} /> },
    { id: 'tools', header: 'Tools', belowOnPhone: true, cell: (row) => <Tools tools={row.tools} onPick={(tool) => change({ tool })} /> },
    { id: 'errors', header: 'Errors', align: right, belowOnPhone: true, cell: (row) => (row.errors > 0 ? <Badge tone="danger">{formatNumber(row.errors)}</Badge> : <span className="text-muted">–</span>) },
    { id: 'latency', header: 'Latency', align: right, belowOnPhone: true, cell: (row) => formatSeconds(row.latency), sortValue: (row) => row.latency },
    { id: 'tokens', header: 'Token usage', align: right, belowOnPhone: true, cell: (row) => <span className="whitespace-nowrap">{usage(row.input_tokens, row.output_tokens)}</span>, sortValue: (row) => row.input_tokens + row.output_tokens },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'started', header: 'Time', belowOnPhone: true, cell: (row) => time(ai, row.started_at), sortValue: (row) => row.started_at },
  ]
  return (
    <>
      <FilterRow ai={ai}>
        <OnlyErrors ai={ai} />
        <Options />
        <ExportButton
          title="AI traces"
          load={() => wholeList(teamId, 'traces', filters)}
          columns={[
            ['id', (row: Trace) => row.id],
            ['name', (row) => row.name],
            ['session_id', (row) => row.session_id],
            ['distinct_id', (row) => row.distinct_id],
            ['time', (row) => row.started_at],
            ['models', (row) => row.models.join(', ')],
            ['tools', (row) => row.tools.join(', ')],
            ['calls', (row) => row.generations],
            ['errors', (row) => row.errors],
            ['latency', (row) => row.latency],
            ['input_tokens', (row) => row.input_tokens],
            ['output_tokens', (row) => row.output_tokens],
            ['cost_usd', (row) => row.cost],
          ]}
        />
      </FilterRow>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <SearchBox ai={ai} />
        {search.session !== undefined && <Button onClick={() => change({ session: undefined })}>Session: {shortId(search.session)} ✕</Button>}
      </div>
      <List
        ai={ai}
        label="Traces"
        columns={columns}
        list={list}
        rowKey={(row) => row.id}
        selectedKey={search.trace ?? null}
        rowLink={(row) => openLink(ai, row.id)}
        rowMenu={(row) => [
          { label: 'Open full page', icon: <Waypoints size={14} aria-hidden />, link: { to: '/project/$teamId/ai/traces/$traceId', params: { teamId, traceId: row.id } } },
          row.session_id !== '' && {
            label: 'Open its session',
            icon: <BotMessageSquare size={14} aria-hidden />,
            onSelect: () => change({ view: 'sessions', session: row.session_id, trace: undefined, event: undefined }),
          },
          { label: 'Only traces of this user', icon: <UserRound size={14} aria-hidden />, onSelect: () => change({ user: row.distinct_id }) },
          { label: 'Copy trace ID', icon: <Copy size={14} aria-hidden />, onSelect: () => copy(row.id) },
        ]}
      />
      <TraceDrawer ai={ai} rows={rows.map(({ id }) => ({ trace: id }))} hasMore={list.more.hasMore} onMore={() => list.more.load()} />
    </>
  )
}

export function GenerationsTab({ ai }: { ai: AiState }) {
  const { teamId, change } = ai
  const filters: ListFilters = { ...ai.sorted, event: '$ai_generation' }
  const list = useAiList(teamId, 'events', filters)
  const [showSaid] = useShowSaid()
  const rows = list.rows ?? []
  const said = usePreviews(teamId, 'events', rows.map(({ uuid }) => uuid), 200, showSaid)
  const text = (row: EventRow): Preview | undefined => said.byId.get(row.uuid)
  const columns: Column<EventRow>[] = [
    {
      id: 'id',
      header: 'ID',
      cell: (row) => (
        <span className="font-mono text-xs" title={row.uuid}>
          {shortId(row.uuid)}
        </span>
      ),
    },
    ...(showSaid
      ? ([
          { id: 'input', header: 'Input', belowOnPhone: true, cell: (row) => <Said text={text(row)?.input} isPending={said.isPending} /> },
          { id: 'output', header: 'Output', belowOnPhone: true, cell: (row) => <Said text={text(row)?.output} isPending={said.isPending} /> },
        ] satisfies Column<EventRow>[])
      : []),
    { id: 'person', header: 'Person', belowOnPhone: true, cell: (row) => <PersonName person={{ distinctId: row.distinct_id }} /> },
    { id: 'tools', header: 'Tools', belowOnPhone: true, cell: (row) => <Tools tools={row.tools} onPick={(tool) => change({ tool })} /> },
    {
      id: 'model',
      header: 'Model',
      cell: (row) => (
        <span className="wrap-anywhere">
          {row.model || row.name || 'Not known'} {row.is_error && <Badge tone="danger">Error</Badge>}
        </span>
      ),
      sortValue: (row) => row.model,
    },
    { id: 'provider', header: 'Provider', belowOnPhone: true, cell: (row) => row.provider || '–' },
    { id: 'trace', header: 'Trace', belowOnPhone: true, cell: (row) => <span className="font-mono text-xs" title={row.trace_id}>{shortId(row.trace_id) || '–'}</span> },
    { id: 'latency', header: 'Latency', align: right, belowOnPhone: true, cell: (row) => formatSeconds(row.latency), sortValue: (row) => row.latency },
    { id: 'tokens', header: 'Token usage', align: right, belowOnPhone: true, cell: (row) => <span className="whitespace-nowrap">{usage(row.input_tokens, row.output_tokens)}</span>, sortValue: (row) => row.input_tokens },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'time', header: 'Time', belowOnPhone: true, cell: (row) => time(ai, row.timestamp), sortValue: (row) => row.timestamp },
  ]
  return (
    <>
      <FilterRow ai={ai}>
        <OnlyErrors ai={ai} />
        <Options />
        <ExportButton
          title="AI generations"
          load={() => wholeList(teamId, 'events', filters)}
          columns={[
            ['uuid', (row: EventRow) => row.uuid],
            ['trace_id', (row) => row.trace_id],
            ['name', (row) => row.name],
            ['distinct_id', (row) => row.distinct_id],
            ['time', (row) => row.timestamp],
            ['model', (row) => row.model],
            ['provider', (row) => row.provider],
            ['tools', (row) => row.tools.join(', ')],
            ['error', (row) => row.error],
            ['latency', (row) => row.latency],
            ['input_tokens', (row) => row.input_tokens],
            ['output_tokens', (row) => row.output_tokens],
            ['cost_usd', (row) => row.cost],
          ]}
        />
      </FilterRow>
      <List
        ai={ai}
        label="Generations"
        columns={columns}
        columnChoice={{ key: 'ai-generations', defaults: columns.map(({ id }) => id).filter((id) => id !== 'provider' && id !== 'trace') }}
        list={list}
        rowKey={(row) => row.uuid}
        selectedKey={ai.search.event ?? null}
        // Without a trace there is nothing to open, and the page of the trace says so.
        rowLink={(row) => openLink(ai, row.trace_id || 'none', row.uuid)}
        expand={(row) => <WholePreview teamId={teamId} row={row} />}
        rowMenu={(row) => [
          { label: 'Only this model', icon: <SlidersHorizontal size={14} aria-hidden />, disabled: row.model === '', onSelect: () => change({ model: row.model }) },
          { label: 'Only calls of this user', icon: <UserRound size={14} aria-hidden />, onSelect: () => change({ user: row.distinct_id }) },
          { label: 'Copy ID', icon: <Copy size={14} aria-hidden />, onSelect: () => copy(row.uuid) },
          { label: 'Copy trace ID', icon: <Copy size={14} aria-hidden />, disabled: row.trace_id === '', onSelect: () => copy(row.trace_id) },
        ]}
      />
      <TraceDrawer ai={ai} rows={rows.map(({ trace_id, uuid }) => ({ trace: trace_id || 'none', event: uuid }))} hasMore={list.more.hasMore} onMore={() => list.more.load()} />
    </>
  )
}

/** More of what was said, below a row. */
function WholePreview({ teamId, row }: { teamId: number; row: EventRow }) {
  const { isPending, byId } = usePreviews(teamId, 'events', [row.uuid], 4000)
  const said = byId.get(row.uuid)
  if (isPending) return <Skeleton className="m-4 h-10" />
  return (
    <div className="grid gap-3 p-4 md:grid-cols-2">
      {(
        [
          ['Input', said?.input],
          ['Output', said?.output],
        ] as const
      ).map(([title, text]) => (
        <section key={title} aria-label={title} className="min-w-0">
          <h3 className="mb-1 text-xs font-medium text-muted">{title}</h3>
          <p className="max-h-80 overflow-y-auto whitespace-pre-wrap wrap-anywhere">{text || <span className="text-muted">Nothing in this event</span>}</p>
        </section>
      ))}
      {row.is_error && <p className="font-mono text-xs text-danger wrap-anywhere md:col-span-2">{row.error || 'Unknown error'}</p>}
    </div>
  )
}

export function UsersTab({ ai }: { ai: AiState }) {
  const { teamId, change } = ai
  const list = useAiList(teamId, 'users', ai.sorted)
  const pick = (row: UserUse) => change({ view: 'traces', user: row.distinct_id, sort: undefined, asc: undefined })
  const number = (id: 'traces' | 'generations' | 'errors', header: string): Column<UserUse> => ({
    id,
    header,
    align: right,
    belowOnPhone: true,
    cell: (row) => formatNumber(row[id]),
    sortValue: (row) => row[id],
  })
  const columns: Column<UserUse>[] = [
    { id: 'person', header: 'Person', cell: (row) => <PersonName person={{ distinctId: row.distinct_id }} /> },
    { id: 'traces', header: 'Traces', align: right, cell: (row) => <PickButton onClick={() => pick(row)}>{formatNumber(row.traces)}</PickButton>, sortValue: (row) => row.traces },
    number('generations', 'Generations'),
    number('errors', 'Errors'),
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'first_seen', header: 'First seen', belowOnPhone: true, cell: (row) => time(ai, row.first_seen), sortValue: (row) => row.first_seen },
    { id: 'last_seen', header: 'Last seen', belowOnPhone: true, cell: (row) => time(ai, row.last_seen), sortValue: (row) => row.last_seen },
  ]
  return (
    <>
      <FilterRow ai={ai}>
        <ExportButton
          title="AI users"
          load={() => wholeList(teamId, 'users', ai.sorted)}
          columns={[
            ['distinct_id', (row: UserUse) => row.distinct_id],
            ['traces', (row) => row.traces],
            ['generations', (row) => row.generations],
            ['errors', (row) => row.errors],
            ['cost_usd', (row) => row.cost],
            ['first_seen', (row) => row.first_seen],
            ['last_seen', (row) => row.last_seen],
          ]}
        />
      </FilterRow>
      <List
        ai={ai}
        label="Users"
        columns={columns}
        list={list}
        rowKey={(row) => row.distinct_id}
        rowMenu={(row) => [
          { label: 'Show traces', icon: <Waypoints size={14} aria-hidden />, onSelect: () => pick(row) },
          { label: 'Open the person', icon: <UserRound size={14} aria-hidden />, link: { to: '/project/$teamId/person/$distinctId', params: { teamId, distinctId: row.distinct_id } } },
          { label: 'Copy distinct ID', icon: <Copy size={14} aria-hidden />, onSelect: () => copy(row.distinct_id) },
        ]}
      />
    </>
  )
}

function InsightLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <AppLink href={href} className="inline-flex h-7 items-center gap-1.5 rounded-md border border-line px-2 text-xs font-medium hover:bg-sunken">
      <ChartLine size={14} aria-hidden />
      {children}
    </AppLink>
  )
}

/** Columns of numbers that errors and tools both have. */
function numbers<Row>(columns: readonly [id: string, header: string, read: (row: Row) => number][]): Column<Row>[] {
  return columns.map(([id, header, read]) => ({ id, header, align: right, belowOnPhone: true, cell: (row: Row) => formatNumber(read(row)), sortValue: read }))
}

const seen = <Row extends { first_seen: string; last_seen: string }>(ai: AiState): Column<Row>[] => [
  { id: 'first_seen', header: 'First seen', belowOnPhone: true, cell: (row) => time(ai, row.first_seen), sortValue: (row) => row.first_seen },
  { id: 'last_seen', header: 'Last seen', belowOnPhone: true, cell: (row) => time(ai, row.last_seen), sortValue: (row) => row.last_seen },
]

export function ErrorsTab({ ai }: { ai: AiState }) {
  const { teamId, change } = ai
  const list = useAiList(teamId, 'errors', ai.sorted)
  const pick = (row: ErrorUse) => change({ view: 'traces', error: row.message, sort: undefined, asc: undefined })
  const columns: Column<ErrorUse>[] = [
    {
      id: 'message',
      header: 'Error',
      cell: (row) => (
        <PickButton onClick={() => pick(row)}>
          <span className="line-clamp-3 font-mono text-xs" title={row.message}>
            {row.message}
          </span>
        </PickButton>
      ),
    },
    ...numbers<ErrorUse>([
      ['count', 'Times', (row) => row.count],
      ['traces', 'Traces', (row) => row.traces],
      ['generations', 'Generations', (row) => row.generations],
      ['spans', 'Spans', (row) => row.spans],
      ['embeddings', 'Embeddings', (row) => row.embeddings],
      ['sessions', 'Sessions', (row) => row.sessions],
      ['users', 'Users', (row) => row.users],
      ['days', 'Days', (row) => row.days],
    ]),
    ...seen<ErrorUse>(ai),
  ]
  return (
    <>
      <FilterRow ai={ai}>
        <InsightLink href={newInsightLink(teamId, errorTrends(ai), { name: 'AI errors' })}>Error trends</InsightLink>
        <ExportButton
          title="AI errors"
          load={() => wholeList(teamId, 'errors', ai.sorted)}
          columns={[
            ['error', (row: ErrorUse) => row.message],
            ['times', (row) => row.count],
            ['traces', (row) => row.traces],
            ['generations', (row) => row.generations],
            ['spans', (row) => row.spans],
            ['embeddings', (row) => row.embeddings],
            ['sessions', (row) => row.sessions],
            ['users', (row) => row.users],
            ['days', (row) => row.days],
            ['first_seen', (row) => row.first_seen],
            ['last_seen', (row) => row.last_seen],
          ]}
        />
      </FilterRow>
      <p className="mb-2 text-muted">The same error with other IDs and numbers counts as one. Press an error to see its traces.</p>
      <List
        ai={ai}
        label="Errors"
        columns={columns}
        list={list}
        rowKey={(row) => row.message}
        empty={<EmptyState title="No errors in this time" />}
        rowMenu={(row) => [
          { label: 'Show traces', icon: <Waypoints size={14} aria-hidden />, onSelect: () => pick(row) },
          { label: 'Show over time', icon: <ChartLine size={14} aria-hidden />, href: newInsightLink(teamId, errorTrend(ai, row.message), { name: row.message.slice(0, 100) }) },
          { label: 'Copy the message', icon: <Copy size={14} aria-hidden />, onSelect: () => copy(row.message) },
        ]}
      />
    </>
  )
}

const share = (value: number) => `${Math.round(value * 100)}%`

export function ToolsTab({ ai }: { ai: AiState }) {
  const { teamId, change } = ai
  const list = useAiList(teamId, 'tools', ai.sorted)
  /** The dialog with the order, of all tools or around one. */
  const [order, setOrder] = useState<{ tool: string | undefined } | null>(null)
  const pick = (row: ToolUse) => change({ view: 'generations', tool: row.tool, sort: undefined, asc: undefined })
  const columns: Column<ToolUse>[] = [
    {
      id: 'tool',
      header: 'Tool',
      cell: (row) => (
        <PickButton onClick={() => pick(row)}>
          <span className="font-mono text-xs">{row.tool}</span>
        </PickButton>
      ),
    },
    ...numbers<ToolUse>([
      ['calls', 'Calls', (row) => row.calls],
      ['traces', 'Traces', (row) => row.traces],
      ['users', 'Users', (row) => row.users],
      ['sessions', 'Sessions', (row) => row.sessions],
      ['results', 'Runs', (row) => row.results],
    ]),
    {
      id: 'failures',
      header: 'Failed',
      align: right,
      belowOnPhone: true,
      cell: (row) =>
        row.results === 0 ? (
          <span className="text-muted" title="No span has the name of this tool">
            –
          </span>
        ) : (
          <span title={`${formatNumber(row.failures)} of ${formatNumber(row.results)} runs`}>{share(row.failures / row.results)}</span>
        ),
      sortValue: (row) => row.failures,
    },
    { id: 'alone', header: 'Alone', align: right, belowOnPhone: true, cell: (row) => <span title="Part of the calls where it was the only tool">{share(row.alone)}</span>, sortValue: (row) => row.alone },
    ...numbers<ToolUse>([['days', 'Days', (row) => row.days]]),
    ...seen<ToolUse>(ai),
  ]
  return (
    <>
      <FilterRow ai={ai}>
        <InsightLink href={newInsightLink(teamId, toolTrends(ai))}>Tool trends</InsightLink>
        <InsightLink href={newInsightLink(teamId, toolPairs(ai))}>Used together</InsightLink>
        <Button size="sm" icon={<ListOrdered size={14} aria-hidden />} onClick={() => setOrder({ tool: ai.filters.tool })}>
          Order of tools
        </Button>
        <ExportButton
          title="AI tools"
          load={() => wholeList(teamId, 'tools', ai.sorted)}
          columns={[
            ['tool', (row: ToolUse) => row.tool],
            ['calls', (row) => row.calls],
            ['traces', (row) => row.traces],
            ['users', (row) => row.users],
            ['sessions', (row) => row.sessions],
            ['runs', (row) => row.results],
            ['failed', (row) => row.failures],
            ['alone', (row) => row.alone],
            ['days', (row) => row.days],
            ['first_seen', (row) => row.first_seen],
            ['last_seen', (row) => row.last_seen],
          ]}
        />
      </FilterRow>
      <List
        ai={ai}
        label="Tools"
        columns={columns}
        list={list}
        rowKey={(row) => row.tool}
        empty={<EmptyState title="No tool was called in this time">Tools are found in the answers of models and in the property <code className="font-mono text-xs">$ai_tools_called</code>.</EmptyState>}
        rowMenu={(row) => [
          { label: 'Show generations', icon: <Waypoints size={14} aria-hidden />, onSelect: () => pick(row) },
          { label: 'Show over time', icon: <ChartLine size={14} aria-hidden />, href: newInsightLink(teamId, toolTrend(ai, row.tool), { name: `Calls of ${row.tool}` }) },
          { label: 'Show what comes before and after', icon: <ListOrdered size={14} aria-hidden />, onSelect: () => setOrder({ tool: row.tool }) },
          { label: 'Copy the name', icon: <Copy size={14} aria-hidden />, onSelect: () => copy(row.tool) },
        ]}
      />
      {order && <ToolOrder ai={ai} tool={order.tool} onClose={() => setOrder(null)} />}
    </>
  )
}

export function FeedbackTab({ ai }: { ai: AiState }) {
  const { teamId } = ai
  const list = useAiList(teamId, 'events', { ...ai.filters, event: '$ai_feedback' })
  const rows = list.rows ?? []
  const columns: Column<EventRow>[] = [
    { id: 'text', header: 'Feedback', cell: (row) => <span className="line-clamp-3 wrap-anywhere">{row.text || 'Without a text'}</span> },
    { id: 'person', header: 'Person', belowOnPhone: true, cell: (row) => <PersonName person={{ distinctId: row.distinct_id }} /> },
    { id: 'when', header: 'Time', belowOnPhone: true, cell: (row) => time(ai, row.timestamp) },
  ]
  return (
    <>
      <FilterRow ai={ai} />
      <List
        ai={ai}
        label="Feedback"
        columns={columns}
        list={list}
        rowKey={(row) => row.uuid}
        rowLink={(row) => openLink(ai, row.trace_id || 'none')}
        empty={
          <EmptyState title="No feedback in this time">
            It comes from events with the name <code className="font-mono text-xs">$ai_feedback</code>.
          </EmptyState>
        }
      />
      <TraceDrawer ai={ai} rows={rows.map(({ trace_id }) => ({ trace: trace_id || 'none' }))} hasMore={list.more.hasMore} onMore={() => list.more.load()} />
    </>
  )
}
