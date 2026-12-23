import { queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'

/** Costs are US dollars, latencies seconds. */
export interface Overview {
  totals: {
    traces: number
    generations: number
    errors: number
    users: number
    cost: number
    input_tokens: number
    output_tokens: number
    latency_avg: number | null
    latency_p95: number | null
    /** Calls to models without a known price. */
    without_cost: number
  }
  /** Days without calls are left out. */
  days: {
    day: string
    generations: number
    errors: number
    cost: number
    input_tokens: number
    output_tokens: number
    latency_p95: number | null
  }[]
  models: ModelUse[]
  users: UserUse[]
  errors: ErrorUse[]
  tools: ToolUse[]
}

export interface ModelUse {
  model: string
  provider: string
  generations: number
  errors: number
  cost: number
  input_tokens: number
  output_tokens: number
  latency_avg: number | null
  latency_p95: number | null
}
export interface UserUse {
  distinct_id: string
  traces: number
  generations: number
  errors: number
  cost: number
  last_seen: string
}
export interface ErrorUse {
  message: string
  count: number
  last_seen: string
  trace_id: string
}
export interface ToolUse {
  tool: string
  calls: number
  traces: number
  users: number
  last_seen: string
}

export interface Trace {
  id: string
  name: string
  session_id: string
  distinct_id: string
  started_at: string
  events: number
  generations: number
  errors: number
  models: string[]
  cost: number
  input_tokens: number
  output_tokens: number
  latency: number
}

export interface TraceEvent {
  uuid: string
  event: string
  timestamp: string
  span_id: string
  parent_id: string
  name: string
  distinct_id: string
  model: string
  provider: string
  cost: number | null
  input_tokens: number | null
  output_tokens: number | null
  latency: number | null
  is_error: boolean
  error: string
}

export interface TraceDetail {
  trace: Trace
  events: TraceEvent[]
  /** There are more events than the server gives. */
  is_cut: boolean
}

export interface EventDetail {
  uuid: string
  event: string
  timestamp: string
  distinct_id: string
  properties: Record<string, unknown>
}

export interface EventRow {
  uuid: string
  event: string
  timestamp: string
  trace_id: string
  name: string
  distinct_id: string
  model: string
  provider: string
  cost: number | null
  input_tokens: number | null
  output_tokens: number | null
  latency: number | null
  is_error: boolean
  /** Of feedback and metrics. */
  text: string
}

export interface Session {
  id: string
  distinct_id: string
  traces: number
  generations: number
  errors: number
  cost: number
  started_at: string
  last_seen: string
}

export interface Filters {
  date_from: string | null
  date_to: string | null
  model?: string | undefined
  user?: string | undefined
  filter_test_accounts?: true | undefined
}

export interface Rows<T> {
  results: T[]
  has_more: boolean
}

const PAGE = 100
const load = <T>(teamId: number, what: string, query: Record<string, unknown> = {}) =>
  queryOptions({
    queryKey: ['ai', teamId, what, query],
    queryFn: ({ signal }) =>
      request<T>('GET', projectPath(teamId, `ai/${what}`), { query: query as Record<string, string>, signal }),
    refetchOnWindowFocus: false,
  })

export const overviewQuery = (teamId: number, filters: Filters) => load<Overview>(teamId, 'overview/', { ...filters })

export interface TraceFilters extends Filters {
  errors?: boolean | undefined
  search?: string | undefined
  sort?: string | undefined
  offset: number
}
export const tracesQuery = (teamId: number, filters: TraceFilters) =>
  load<Rows<Trace>>(teamId, 'traces/', { ...filters, limit: PAGE })

export const eventsQuery = (teamId: number, filters: Filters & { event?: string; trace_id?: string; errors?: boolean | undefined; offset: number }) =>
  load<Rows<EventRow>>(teamId, 'events/', { ...filters, limit: PAGE })

export const sessionsQuery = (teamId: number, filters: Filters & { offset: number }) =>
  load<Rows<Session>>(teamId, 'sessions/', { ...filters, limit: PAGE })

export const traceQuery = (teamId: number, id: string) =>
  load<TraceDetail>(teamId, `traces/${encodeURIComponent(id)}/`)

export const eventQuery = (teamId: number, uuid: string) => load<EventDetail>(teamId, `events/${uuid}/`)

export interface Prompt {
  id: string
  name: string
  /** Text, or a list of messages. */
  prompt: unknown
  config: Record<string, unknown> | null
  version: number
  latest_version: number
  is_latest: boolean
  version_description: string | null
  labels: string[]
  created_by: { first_name: string; email: string } | null
  created_at: string
}

export interface PromptDetail {
  prompt: Prompt
  versions: Prompt[]
  labels: { name: string; version: number }[]
  /** Prompts that contain this one, by a label or a version of it. */
  referenced_by: { name: string; label: string | null; version: number | null }[]
}

const promptPath = (teamId: number, name: string, rest = '') =>
  projectPath(teamId, `llm_prompts/name/${encodeURIComponent(name)}/${rest}`)

export const promptsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['ai-prompts', teamId],
    queryFn: ({ signal }) => request<{ results: Prompt[] }>('GET', projectPath(teamId, 'llm_prompts/'), { query: { content: 'none' }, signal }),
  })

export const promptQuery = (teamId: number, name: string) =>
  queryOptions({
    queryKey: ['ai-prompts', teamId, name],
    queryFn: ({ signal }) =>
      request<PromptDetail>('GET', projectPath(teamId, `llm_prompts/resolve/name/${encodeURIComponent(name)}/`), { signal }),
  })

export const createPrompt = (teamId: number, body: { name: string; prompt: string }) =>
  request<Prompt>('POST', projectPath(teamId, 'llm_prompts/'), { body })

export const publishPrompt = (
  teamId: number,
  name: string,
  body: { base_version: number; prompt?: unknown; config?: unknown; version_description?: string },
) => request<Prompt>('PATCH', promptPath(teamId, name), { body })

export const setPromptLabel = (teamId: number, name: string, label: string, version: number) =>
  request('PUT', promptPath(teamId, name, `labels/${encodeURIComponent(label)}/`), { body: { version } })

export const removePromptLabel = (teamId: number, name: string, label: string) =>
  request('DELETE', promptPath(teamId, name, `labels/${encodeURIComponent(label)}/`))

export const archivePrompt = (teamId: number, name: string) => request('POST', promptPath(teamId, name, 'archive/'))
