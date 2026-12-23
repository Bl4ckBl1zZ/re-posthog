import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { Bookmark, Pause, Play, ScrollText, Settings, Trash2, X } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { MultiCombobox } from '@/components/combobox'
import { DateRangePicker } from '@/components/date-range-picker'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Popover } from '@/components/popover'
import { SidePanel } from '@/components/side-panel'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import type { DateRange } from '@/lib/date-range'
import { useIsPhone } from '@/lib/use-phone'
import { useSettled } from '@/lib/use-settled'

import {
  type AttributeFilter,
  createView,
  deleteView,
  hasLogsQuery,
  type Level,
  LEVELS,
  type Log,
  logBarsQuery,
  type LogsFilter,
  logsQuery,
  servicesQuery,
  settingsQuery,
  viewsQuery,
} from './api'
import { AttributeList, Row, Rows, SessionLinks, TraceLink } from './attributes'
import { VolumeChart } from './chart'
import { AttributeFilters } from './filters'
import { formatLogTime, isSet, personOf, sessionOf } from './format'
import { Install } from './install'
import { PersonLink } from './person-link'
import type { LogsSearch } from './routes'
import { useLiveLogs } from './use-live-logs'

const route = getRouteApi('/signed-in/project/$teamId/logs')

const TONES: Record<string, 'danger' | 'warning' | undefined> = { fatal: 'danger', error: 'danger', warn: 'warning' }

export function LogsPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const isPhone = useIsPhone()
  const [text, setText] = useState(search.q ?? '')
  const settled = useSettled(text, 400)
  const change = (next: Partial<typeof search>) => void navigate({ search: { ...search, ...next }, replace: true })
  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, q: settled || undefined }), replace: true })
  }, [navigate, settled])

  const dateRange = useMemo<DateRange>(
    () => ({ date_from: search.from ?? '-1h', date_to: search.to ?? null }),
    [search.from, search.to],
  )
  const filter = useMemo<LogsFilter>(
    () => ({
      dateRange,
      ...(search.q && { searchTerm: search.q }),
      ...(search.levels?.length && { severityLevels: search.levels }),
      ...(search.services?.length && { serviceNames: search.services }),
      ...(search.filters?.length && { filterGroup: search.filters }),
      ...(search.session && { sessionId: search.session }),
      ...(search.person && { personId: search.person }),
    }),
    [dateRange, search],
  )
  const isLive = search.live === true
  const list = useInfiniteQuery({ ...logsQuery(team.id, filter), enabled: !isLive })
  const live = useLiveLogs(team.id, filter, isLive)
  const bars = useQuery({ ...logBarsQuery(team.id, filter), ...(isLive && { refetchInterval: 10_000 }) })
  const services = useQuery(servicesQuery(team.id, filter))
  const any = useQuery(hasLogsQuery(team.id))
  const rows = isLive ? live.logs : list.data?.pages.flatMap(({ results }) => results)

  // The list moves on. What is open next to it stays until it is closed.
  const [kept, setKept] = useState<Log | null>(null)
  const open = rows?.find(({ uuid }) => uuid === search.open) ?? (kept?.uuid === search.open ? kept : null)
  const show = (log: Log | null) => {
    setKept(log)
    change({ open: log?.uuid })
  }
  const addFilter = (added: AttributeFilter) => change({ filters: [...(search.filters ?? []), added] })

  if (any.data?.hasLogs === false && rows?.length === 0) {
    return (
      <>
        <PageHeader title="Logs" description="What your servers and apps write down, sent with OpenTelemetry." />
        <Install product="logs" />
      </>
    )
  }

  const all: Column<Log>[] = [
    {
      id: 'time',
      header: `Time (${team.timezone})`,
      width: isPhone ? '6.5rem' : '12.5rem',
      cell: (log) => (
        <button
          type="button"
          aria-pressed={log.uuid === search.open}
          onClick={() => show(log.uuid === search.open ? null : log)}
          className="rounded-sm font-mono text-xs text-accent tabular-nums hover:underline"
        >
          {isPhone ? formatLogTime(log.timestamp, team.timezone).slice(11, 19) : formatLogTime(log.timestamp, team.timezone)}
        </button>
      ),
    },
    { id: 'level', header: 'Level', width: '5rem', cell: (log) => <LevelBadge level={log.severity_text} /> },
    { id: 'service', header: 'Service', width: '9rem', cell: (log) => log.service_name },
    {
      id: 'body',
      header: 'Message',
      width: isPhone ? '30rem' : '50rem',
      cell: (log) => <span className="font-mono text-xs">{log.body || log.event_name}</span>,
    },
  ]
  // The message is what people look for: a phone has no room for more before it.
  const columns = isPhone ? all.filter(({ id }) => id !== 'service') : all
  return (
    <>
      <PageHeader
        title="Logs"
        description="What your servers and apps write down, sent with OpenTelemetry."
        actions={
          <>
            <Button
              icon={isLive ? <Pause size={14} aria-hidden /> : <Play size={14} aria-hidden />}
              onClick={() => change({ live: isLive ? undefined : true })}
            >
              {isLive ? 'Stop live' : 'Live'}
            </Button>
            <Views
              onPick={(filters) => {
                setText(filters.q ?? '')
                void navigate({ search: filters })
              }}
              current={{ ...search, live: undefined, open: undefined }}
            />
            <LinkButton
              to="/project/$teamId/logs/settings"
              params={{ teamId: team.id }}
              icon={<Settings size={14} aria-hidden />}
            >
              Settings
            </LinkButton>
          </>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <div className="w-full sm:w-72">
          <Input aria-label="Search in messages" placeholder="Search in messages" value={text} onValueChange={setText} />
        </div>
        {!isLive && (
          <DateRangePicker
            value={dateRange}
            onChange={({ date_from, date_to }) => change({ from: date_from ?? undefined, to: date_to ?? undefined })}
          />
        )}
        <div className="w-full sm:w-56">
          <MultiCombobox
            aria-label="Levels"
            placeholder="All levels"
            options={LEVELS.map((level) => ({ value: level, label: level }))}
            values={search.levels ?? []}
            onChange={(levels) => change({ levels: levels.length > 0 ? (levels as Level[]) : undefined })}
          />
        </div>
        <div className="w-full sm:w-56">
          <MultiCombobox
            aria-label="Services"
            placeholder="All services"
            options={(services.data?.results ?? []).map(({ value, count }) => ({
              value,
              label: value,
              description: count.toLocaleString('en-US'),
            }))}
            values={search.services ?? []}
            onChange={(values) => change({ services: values.length > 0 ? values : undefined })}
            loading={services.isFetching}
            allowCustom
          />
        </div>
        <AttributeFilters
          product="logs"
          dateRange={dateRange}
          filters={search.filters ?? []}
          onChange={(filters) => change({ filters: filters.length > 0 ? filters : undefined })}
        />
        {search.session && <Scope label={`Session ${search.session}`} onClear={() => change({ session: undefined })} />}
        {search.person && <Scope label={`Person ${search.person}`} onClear={() => change({ person: undefined })} />}
      </div>
      <div className="mb-3">
        <Panel>
          {bars.error ? (
            <ErrorState error={bars.error} onRetry={() => void bars.refetch()} />
          ) : bars.data ? (
            <VolumeChart
              title="Logs over time"
              bars={bars.data}
              by="severity"
              order={LEVELS}
              timezone={team.timezone}
              loading={bars.isPlaceholderData}
            />
          ) : (
            <Skeleton className="h-36" />
          )}
        </Panel>
      </div>
      {isLive && live.error && (
        <div className="mb-3">
          <Banner tone="warning">New logs could not be loaded: {live.error.message} Trying again.</Banner>
        </div>
      )}
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Logs"
          columns={columns}
          rows={rows}
          rowKey={(log) => log.uuid}
          height="calc(100dvh - 24rem)"
          selectedKey={search.open ?? null}
          error={isLive ? null : list.isFetchNextPageError ? null : list.error}
          onRetry={() => void list.refetch()}
          {...(!isLive && {
            more: {
              hasMore: list.hasNextPage,
              isLoading: list.isFetchingNextPage,
              error: list.isFetchNextPageError ? list.error : null,
              load: () => void list.fetchNextPage(),
            },
          })}
          empty={
            <EmptyState
              icon={<ScrollText size={20} aria-hidden />}
              title={isLive ? 'Waiting for logs' : 'No logs match'}
            >
              {isLive ? 'New logs that match your filters appear here.' : 'Choose a longer time or fewer filters.'}
            </EmptyState>
          }
        />
      </div>
      <SidePanel
        open={open !== null}
        onClose={() => show(null)}
        title={open ? formatLogTime(open.timestamp, team.timezone) : ''}
        contentKey={open?.uuid ?? ''}
        size="lg"
      >
        {open && <Details log={open} onFilter={addFilter} />}
      </SidePanel>
    </>
  )
}

function LevelBadge({ level }: { level: string }) {
  const tone = TONES[level]
  return <Badge {...(tone && { tone })}>{level}</Badge>
}

function Scope({ label, onClear }: { label: string; onClear: () => void }) {
  return (
    <span className="inline-flex h-8 max-w-full items-center gap-1 rounded-md bg-accent-soft pl-2 text-accent">
      <span className="truncate">{label}</span>
      <IconButton label={`Remove ${label}`} icon={<X size={14} aria-hidden />} onClick={onClear} />
    </span>
  )
}

function pretty(body: string): string {
  if (!/^\s*[[{]/.test(body)) return body
  try {
    return JSON.stringify(JSON.parse(body), null, 2)
  } catch {
    return body
  }
}

function Details({ log, onFilter }: { log: Log; onFilter: (filter: AttributeFilter) => void }) {
  const { team } = useCurrentProject()
  const settings = useQuery(settingsQuery(team.id))
  const session = sessionOf(log, settings.data?.session_id_attribute_keys)
  const person = personOf(log, settings.data?.distinct_id_attribute_keys)
  return (
    <div className="flex flex-col gap-4">
      <CodeBlock code={pretty(log.body)} label="Message" />
      <Rows>
        <Row name="Level">
          <LevelBadge level={log.severity_text} />
        </Row>
        <Row name="Service">{log.service_name || '–'}</Row>
        <Row name="Received">{formatLogTime(log.observed_timestamp, team.timezone)}</Row>
        {log.event_name && <Row name="Event name">{log.event_name}</Row>}
        {log.instrumentation_scope && <Row name="Scope">{log.instrumentation_scope}</Row>}
        {isSet(log.trace_id) && (
          <Row name="Trace">
            <TraceLink teamId={team.id} traceId={log.trace_id} {...(isSet(log.span_id) && { spanId: log.span_id })} />
          </Row>
        )}
        {session && (
          <Row name="Session">
            <SessionLinks teamId={team.id} session={session} />
          </Row>
        )}
        {person && (
          <Row name="Person">
            <PersonLink teamId={team.id} distinctId={person} />
          </Row>
        )}
      </Rows>
      <AttributeList title="Attributes" values={log.attributes} type="log_attribute" onFilter={onFilter} />
      <AttributeList title="Resource" values={log.resource_attributes} type="log_resource_attribute" onFilter={onFilter} />
    </div>
  )
}

/** Filters under a name, for everyone in the project. */
function Views({
  current,
  onPick,
}: {
  current: LogsSearch
  onPick: (filters: LogsSearch) => void
}) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)
  const [naming, setNaming] = useState(false)
  const views = useQuery(viewsQuery(team.id))
  const changed = () => queryClient.invalidateQueries({ queryKey: viewsQuery(team.id).queryKey })
  const create = useMutation({
    mutationFn: ({ name }: { name: string }) => createView(team.id, { name, filters: { ...current } }),
    onSuccess: async () => {
      await changed()
      setNaming(false)
      toast.success('View saved')
    },
  })
  const remove = useMutation({
    mutationFn: (id: string) => deleteView(team.id, id),
    onSuccess: changed,
    onError: (error) => toast.error(error.message),
  })
  return (
    <>
      <Popover
        label="Saved views"
        open={open}
        onOpenChange={setOpen}
        align="end"
        trigger={<Button icon={<Bookmark size={14} aria-hidden />}>Views</Button>}
      >
        <div className="flex w-64 flex-col gap-1 p-2">
          {views.error && <ErrorState error={views.error} />}
          {views.data?.results.length === 0 && <p className="px-2 py-1 text-muted">No saved views yet.</p>}
          {views.data?.results.map((view) => (
            <div key={view.short_id} className="flex items-center gap-1">
              <button
                type="button"
                className="min-w-0 flex-1 truncate rounded-sm px-2 py-1 text-left hover:bg-sunken"
                onClick={() => {
                  onPick(view.filters)
                  setOpen(false)
                }}
              >
                {view.name}
              </button>
              <IconButton
                label={`Delete ${view.name}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => remove.mutate(view.short_id)}
              />
            </div>
          ))}
          <Button
            onClick={() => {
              setOpen(false)
              setNaming(true)
            }}
          >
            Save current filters
          </Button>
        </div>
      </Popover>
      <Dialog open={naming} onOpenChange={setNaming} title="Save view">
        <Form<{ name: string }> onSubmit={create.mutate} error={create.error}>
          <TextField label="Name" name="name" required autoFocus />
          <DialogActions>
            <Button type="submit" variant="primary" loading={create.isPending}>
              Save
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </>
  )
}
