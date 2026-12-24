import { queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'

export interface TemplateInput {
  key: string
  type: 'string' | 'text' | 'json' | 'dictionary' | 'choice'
  label: string
  description: string
  required: boolean
  secret: boolean
  default: unknown
  /** Instead of `default` if only events of error tracking are sent, or null. */
  issue_default: unknown
  choices: string[]
}

export interface Template {
  id: string
  name: string
  description: string
  inputs: TemplateInput[]
}

export type Inputs = Record<string, unknown>

/** PostHog's format. */
export interface DestinationFilters {
  events?: { id: string | null; name?: string; type?: string; properties?: PropertyFilter[] }[]
  actions?: { id: number; name?: string; type?: string; properties?: PropertyFilter[] }[]
  properties?: PropertyFilter[]
  filter_test_accounts?: boolean
}

/** Sends less often than an event comes. */
export interface Masking {
  /** Once for all people, for each person, or for each person and name of an event. */
  by: 'all' | 'person' | 'person_event'
  /** `null`: once in a day in UTC. */
  seconds: number | null
  /** After so many events the next one is sent, also before the time is over. */
  events?: number | null
}

/** Another content for some of the events. The first that fits counts. */
export interface Mapping {
  filters: DestinationFilters
  /** Those that are missing are the same as for all events. Never an address or a secret. */
  inputs: Inputs
}

export const MAX_MAPPINGS = 20

export interface Author {
  id: number
  first_name: string
  email: string
}

export interface DayCount {
  day: string
  sent: number
  failed: number
}

export interface Destination {
  id: string
  name: string
  description: string
  template_id: string
  /** Secrets that are set are `{ secret: true }`. */
  inputs: Inputs
  filters: DestinationFilters
  /** `null`: every event is sent. */
  masking: Masking | null
  mappings: Mapping[]
  enabled: boolean
  disabled_reason: string | null
  /** Why one that was moved from PostHog is off, and what to do. */
  moved_note: string | null
  failures: number
  failing_since: string | null
  created_by: Author | null
  created_at: string
  updated_at: string
  last_day: { sent: number; failed: number; pending: number }
  /** Only in the list. */
  last_week?: DayCount[]
}

export type DestinationInput = Pick<Destination, 'name' | 'description' | 'template_id' | 'inputs' | 'filters' | 'masking'> & Partial<Pick<Destination, 'mappings'>>

/** An event as a person can change it for a test. */
export interface TestEvent {
  uuid?: string | null
  event: string
  distinct_id: string
  timestamp?: string | null
  properties: Record<string, unknown>
  person: { id?: string | null; properties: Record<string, unknown> }
}

export interface TestResult {
  ok: boolean
  error: string | null
  status_code: number | null
  answer: string
  event: string
  is_example: boolean
  /** The event does not match the filters. */
  is_skipped: boolean
  /** Nothing has left the server. */
  is_pretended: boolean
  /** What was sent, or would be. Without secrets. */
  request: { method: string | null; to: string; headers: [name: string, value: string][]; body: string } | null
}

export const DELIVERY_STATES = ['pending', 'sent', 'failed', 'skipped'] as const
export type DeliveryState = (typeof DELIVERY_STATES)[number]

export interface Delivery {
  id: number
  event_uuid: string
  event: string
  event_timestamp: string
  /** Missing for old ones. */
  distinct_id: string | null
  status: DeliveryState
  attempts: number
  next_at: string
  status_code: number | null
  error: string | null
  duration_ms: number | null
  created_at: string
  finished_at: string | null
}

export interface DeliveryFilters {
  /** Several with commas between them. */
  status?: string | undefined
  date_from?: string | undefined
  date_to?: string | undefined
  /** Distinct id. */
  person?: string | undefined
  search?: string | undefined
}

export interface MetricPoint {
  at: string
  sent: number
  failed: number
  skipped: number
  pending: number
}

export type MetricInterval = 'hour' | 'day' | 'week'
export interface MetricRange {
  date_from: string | null
  date_to: string | null
  interval: MetricInterval
}

export const RUN_STATES = ['waiting', 'running', 'done', 'failed', 'cancelled'] as const
export type RunState = (typeof RUN_STATES)[number]

export interface ExportRun {
  id: number
  data_from: string
  data_to: string
  status: RunState
  attempts: number
  rows: number | null
  bytes: number | null
  file: string | null
  error: string | null
  created_at: string
  finished_at: string | null
  /** Of the backfill that it belongs to. */
  backfill_id: number | null
}

export interface ExportPoint {
  at: string
  done: number
  failed: number
  cancelled: number
  rows: number
  bytes: number
}

export interface Backfill {
  id: number
  data_from: string
  data_to: string
  runs: number
  finished: number
  failed: number
  rows: number
  status: 'running' | 'done' | 'failed' | 'cancelled'
  created_by: Author | null
  created_at: string
  finished_at: string | null
}

export interface BatchExport {
  id: string
  name: string
  interval: 'hour' | 'day' | 'week'
  timezone: string
  /** 0 to 23, for days and weeks. */
  start_hour: number
  /** 0 to 6 from Sunday on, for weeks. */
  start_day: number
  /** The last file is that of this time. */
  ends_at: string | null
  format: 'parquet' | 'jsonl'
  compression: string | null
  encryption: string | null
  kms_key_id: string | null
  bucket: string
  region: string
  endpoint: string | null
  prefix: string
  include_events: string[]
  exclude_events: string[]
  filters: PropertyFilter[]
  enabled: boolean
  disabled_reason: string | null
  /** Why one that was moved from PostHog is off, and what to do. */
  moved_note: string | null
  /** It was moved without its access key. */
  needs_key: boolean
  exported_until: string
  created_by: Author | null
  created_at: string
  updated_at: string
  last_run: ExportRun | null
  /** Only in the list. */
  last_week?: DayCount[]
}

export type ExportInput = Pick<
  BatchExport,
  | 'name'
  | 'interval'
  | 'timezone'
  | 'start_hour'
  | 'start_day'
  | 'ends_at'
  | 'format'
  | 'bucket'
  | 'region'
  | 'prefix'
  | 'include_events'
  | 'exclude_events'
  | 'filters'
> & {
  /** Empty: AWS. */
  endpoint: string
  /** Empty: the usual one of the format. */
  compression: string
  /** Empty: as the bucket does it. */
  encryption: string
  kms_key_id: string
  access_key_id?: string
  secret_access_key?: string
}

export const destinationKeys = (teamId: number) => ['destinations', teamId] as const
export const exportKeys = (teamId: number) => ['batch-exports', teamId] as const

export const templatesQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['destination-templates', teamId],
    queryFn: ({ signal }) => request<Template[]>('GET', projectPath(teamId, 'destination_templates'), { signal }),
    staleTime: Infinity,
  })

export const destinationsQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...destinationKeys(teamId), 'list'],
    queryFn: ({ signal }) => request<Destination[]>('GET', projectPath(teamId, 'destinations'), { signal }),
  })

export const destinationQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...destinationKeys(teamId), id],
    queryFn: ({ signal }) => request<Destination>('GET', projectPath(teamId, `destinations/${id}`), { signal }),
  })

export const createDestination = (teamId: number, body: DestinationInput & { enabled: boolean }) =>
  request<Destination>('POST', projectPath(teamId, 'destinations'), { body })

export const updateDestination = (
  teamId: number,
  id: string,
  body: Partial<Omit<DestinationInput, 'template_id'> & { enabled: boolean }>,
) => request<Destination>('PATCH', projectPath(teamId, `destinations/${id}`), { body })

export const deleteDestination = (teamId: number, id: string) =>
  request<undefined>('DELETE', projectPath(teamId, `destinations/${id}`))

/** A copy that is switched off, with the secrets. */
export const duplicateDestination = (teamId: number, id: string) =>
  request<Destination>('POST', projectPath(teamId, `destinations/${id}/duplicate`))

/** Takes a deletion back, for one hour. */
export const restoreDestination = (teamId: number, id: string) =>
  request<Destination>('POST', projectPath(teamId, `destinations/${id}/restore`))

/** An event to test with: the newest that matches, or an older one with `skip`. */
export const getSample = (teamId: number, filters: DestinationFilters, skip: number) =>
  request<{ event: TestEvent; is_example: boolean }>('POST', projectPath(teamId, 'destinations/sample'), { body: { filters, skip } })

export const metricsQuery = (teamId: number, id: string, range: MetricRange) =>
  queryOptions({
    queryKey: [...destinationKeys(teamId), id, 'metrics', range],
    queryFn: ({ signal }) => request<MetricPoint[]>('GET', projectPath(teamId, `destinations/${id}/metrics`), { query: { ...range }, signal }),
  })

export const testDestination = (
  teamId: number,
  body: Pick<DestinationInput, 'template_id' | 'inputs' | 'filters' | 'mappings'> & { id?: string; event?: TestEvent; pretend?: boolean },
) => request<TestResult>('POST', projectPath(teamId, 'destinations/test'), { body })

export const getDeliveries = (teamId: number, id: string, filters: DeliveryFilters, before: number | null, signal: AbortSignal) =>
  request<{ results: Delivery[]; next: number | null; count: number | null }>('GET', projectPath(teamId, `destinations/${id}/deliveries`), {
    query: { ...filters, before },
    signal,
  })

/** How many there are, for the question before all of them are sent again. */
export const deliveryCountQuery = (teamId: number, id: string, filters: DeliveryFilters) =>
  queryOptions({
    queryKey: [...destinationKeys(teamId), id, 'delivery-count', filters],
    queryFn: async ({ signal }) => {
      const { count } = await request<{ count: number | null }>('GET', projectPath(teamId, `destinations/${id}/deliveries`), { query: { ...filters, count: true }, signal })
      return count ?? 0
    },
  })

export const retryDeliveries = (teamId: number, id: string, which: { ids: number[] } | { filter: DeliveryFilters }) =>
  request<{ count: number }>('POST', projectPath(teamId, `destinations/${id}/deliveries/retry`), { body: which })

export const exportsQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...exportKeys(teamId), 'list'],
    queryFn: ({ signal }) => request<BatchExport[]>('GET', projectPath(teamId, 'batch_exports'), { signal }),
  })

export const exportQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...exportKeys(teamId), id],
    queryFn: ({ signal }) => request<BatchExport>('GET', projectPath(teamId, `batch_exports/${id}`), { signal }),
  })

export const createExport = (teamId: number, body: ExportInput & { enabled: boolean }) =>
  request<BatchExport>('POST', projectPath(teamId, 'batch_exports'), { body })

export const updateExport = (teamId: number, id: string, body: Partial<ExportInput> & { enabled?: boolean }) =>
  request<BatchExport>('PATCH', projectPath(teamId, `batch_exports/${id}`), { body })

export const deleteExport = (teamId: number, id: string) =>
  request<undefined>('DELETE', projectPath(teamId, `batch_exports/${id}`))

export const testExport = (teamId: number, body: Partial<ExportInput> & { id?: string }) =>
  request<{ ok: boolean; error: string | null }>('POST', projectPath(teamId, 'batch_exports/test'), { body })

export const restoreExport = (teamId: number, id: string) =>
  request<BatchExport>('POST', projectPath(teamId, `batch_exports/${id}/restore`))

export const exportMetricsQuery = (teamId: number, id: string, range: MetricRange) =>
  queryOptions({
    queryKey: [...exportKeys(teamId), id, 'metrics', range],
    queryFn: ({ signal }) => request<ExportPoint[]>('GET', projectPath(teamId, `batch_exports/${id}/metrics`), { query: { ...range }, signal }),
  })

export interface RunFilters {
  status?: string | undefined
  date_from?: string | undefined
  date_to?: string | undefined
  /** Those that ran last first, instead of those about the newest time. */
  latest?: true | undefined
  backfill?: number | undefined
}

export const getRuns = (teamId: number, id: string, filters: RunFilters, offset: number, signal: AbortSignal) =>
  request<{ results: ExportRun[]; next: number | null }>('GET', projectPath(teamId, `batch_exports/${id}/runs`), { query: { ...filters, offset }, signal })

export const retryRun = (teamId: number, id: string, run: number) =>
  request('POST', projectPath(teamId, `batch_exports/${id}/runs/${run}/retry`))

export const cancelRun = (teamId: number, id: string, run: number) =>
  request('POST', projectPath(teamId, `batch_exports/${id}/runs/${run}/cancel`))

export const backfillsQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...exportKeys(teamId), id, 'backfills'],
    queryFn: ({ signal }) => request<Backfill[]>('GET', projectPath(teamId, `batch_exports/${id}/backfills`), { signal }),
    // Its bar moves while somebody looks.
    refetchInterval: ({ state }) => (state.data?.some(({ status }) => status === 'running') ? 5000 : false),
  })

export const startBackfill = (teamId: number, id: string, body: { from: string; to: string }) =>
  request<{ id: number; runs: number }>('POST', projectPath(teamId, `batch_exports/${id}/runs`), { body })

export const cancelBackfill = (teamId: number, id: string, backfill: number) =>
  request('POST', projectPath(teamId, `batch_exports/${id}/backfills/${backfill}/cancel`))
