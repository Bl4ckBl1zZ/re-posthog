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
  actions?: { id: number; name?: string; type?: string }[]
  properties?: PropertyFilter[]
  filter_test_accounts?: boolean
}

export interface Destination {
  id: string
  name: string
  description: string
  template_id: string
  /** Secrets that are set are `{ secret: true }`. */
  inputs: Inputs
  filters: DestinationFilters
  enabled: boolean
  disabled_reason: string | null
  /** Why one that was moved from PostHog is off, and what to do. */
  moved_note: string | null
  failures: number
  failing_since: string | null
  created_at: string
  updated_at: string
  last_day: { sent: number; failed: number; pending: number }
}

export type DestinationInput = Pick<Destination, 'name' | 'description' | 'template_id' | 'inputs' | 'filters'>

export interface TestResult {
  ok: boolean
  error: string | null
  status_code: number | null
  answer: string
  event: string
  is_example: boolean
}

export const DELIVERY_STATES = ['pending', 'sent', 'failed', 'skipped'] as const
export type DeliveryState = (typeof DELIVERY_STATES)[number]

export interface Delivery {
  id: number
  event_uuid: string
  event: string
  event_timestamp: string
  status: DeliveryState
  attempts: number
  next_at: string
  status_code: number | null
  error: string | null
  duration_ms: number | null
  created_at: string
  finished_at: string | null
}

export interface ExportRun {
  id: number
  data_from: string
  data_to: string
  status: 'waiting' | 'running' | 'done' | 'failed'
  attempts: number
  rows: number | null
  bytes: number | null
  file: string | null
  error: string | null
  created_at: string
  finished_at: string | null
}

export interface BatchExport {
  id: string
  name: string
  interval: 'hour' | 'day'
  format: 'parquet' | 'jsonl'
  bucket: string
  region: string
  endpoint: string | null
  prefix: string
  include_events: string[]
  exclude_events: string[]
  enabled: boolean
  disabled_reason: string | null
  /** Why one that was moved from PostHog is off, and what to do. */
  moved_note: string | null
  /** It was moved without its access key. */
  needs_key: boolean
  exported_until: string
  created_at: string
  updated_at: string
  last_run: ExportRun | null
}

export type ExportInput = Pick<
  BatchExport,
  'name' | 'interval' | 'format' | 'bucket' | 'region' | 'prefix' | 'include_events' | 'exclude_events'
> & { endpoint: string; access_key_id?: string; secret_access_key?: string }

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

export const createDestination = (teamId: number, body: DestinationInput) =>
  request<Destination>('POST', projectPath(teamId, 'destinations'), { body })

export const updateDestination = (
  teamId: number,
  id: string,
  body: Partial<Omit<DestinationInput, 'template_id'> & { enabled: boolean }>,
) => request<Destination>('PATCH', projectPath(teamId, `destinations/${id}`), { body })

export const deleteDestination = (teamId: number, id: string) =>
  request<undefined>('DELETE', projectPath(teamId, `destinations/${id}`))

export const testDestination = (
  teamId: number,
  body: Pick<DestinationInput, 'template_id' | 'inputs' | 'filters'> & { id?: string },
) => request<TestResult>('POST', projectPath(teamId, 'destinations/test'), { body })

export const getDeliveries = (
  teamId: number,
  id: string,
  { status, before, signal }: { status: DeliveryState | undefined; before: number | null; signal: AbortSignal },
) => {
  const query = new URLSearchParams()
  if (status) query.set('status', status)
  if (before !== null) query.set('before', String(before))
  return request<{ results: Delivery[]; next: number | null }>(
    'GET',
    projectPath(teamId, `destinations/${id}/deliveries?${query.toString()}`),
    { signal },
  )
}

export const retryDeliveries = (teamId: number, id: string, ids?: number[]) =>
  request<{ count: number }>('POST', projectPath(teamId, `destinations/${id}/deliveries/retry`), {
    body: ids ? { ids } : {},
  })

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

export const createExport = (teamId: number, body: ExportInput) =>
  request<BatchExport>('POST', projectPath(teamId, 'batch_exports'), { body })

export const updateExport = (teamId: number, id: string, body: Partial<ExportInput> & { enabled?: boolean }) =>
  request<BatchExport>('PATCH', projectPath(teamId, `batch_exports/${id}`), { body })

export const deleteExport = (teamId: number, id: string) =>
  request<undefined>('DELETE', projectPath(teamId, `batch_exports/${id}`))

export const testExport = (teamId: number, body: Partial<ExportInput> & { id?: string }) =>
  request<{ ok: boolean; error: string | null }>('POST', projectPath(teamId, 'batch_exports/test'), { body })

export const getRuns = (teamId: number, id: string, offset: number, signal: AbortSignal) =>
  request<{ results: ExportRun[]; next: number | null }>(
    'GET',
    projectPath(teamId, `batch_exports/${id}/runs?offset=${offset}`),
    { signal },
  )

export const backfillExport = (teamId: number, id: string, body: { from: string; to: string }) =>
  request<{ runs: number }>('POST', projectPath(teamId, `batch_exports/${id}/runs`), { body })
