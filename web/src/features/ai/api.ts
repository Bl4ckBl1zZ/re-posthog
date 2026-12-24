import { queryOptions, useInfiniteQuery, useQueries } from '@tanstack/react-query'
import { useMemo } from 'react'

import type { Pages } from '@/api/pages'
import type { QueryNode } from '@/api/query'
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
  first_seen: string
  last_seen: string
}
export interface ErrorUse {
  message: string
  count: number
  traces: number
  generations: number
  spans: number
  embeddings: number
  sessions: number
  users: number
  /** On how many days. */
  days: number
  first_seen: string
  last_seen: string
  /** One that has it. */
  trace_id: string
}
export interface ToolUse {
  tool: string
  /** How often a model asked for it. */
  calls: number
  /** Spans with its name, and those of them that failed. */
  results: number
  failures: number
  traces: number
  users: number
  sessions: number
  /** Part of the calls where it was the only tool, from 0 to 1. */
  alone: number
  days: number
  first_seen: string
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
  /** Tools that models asked for. */
  tools: string[]
  cost: number
  input_tokens: number
  output_tokens: number
  latency: number
}

export interface TraceEvent {
  uuid: string
  event: string
  timestamp: string
  /** When the step began. SDKs send it when it is over. */
  started_at: string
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
  error: string
  /** Tools that the model asked for. */
  tools: string[]
  /** Of feedback and metrics. */
  text: string
}

export interface Session {
  id: string
  /** That of its first trace with a name. */
  name: string
  /** Seconds, of all traces. */
  latency: number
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
  /** `PropertyFilter[]` as JSON. */
  properties?: string | undefined
  /** Only with this error, as the list of errors writes it. */
  error?: string | undefined
  /** Only where a model asked for this tool. */
  tool?: string | undefined
  errors?: boolean | undefined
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

export interface ListFilters extends Filters {
  sort?: string | undefined
  ascending?: true | undefined
  search?: string | undefined
  session?: string | undefined
  event?: string | undefined
}

interface Lists {
  traces: Trace
  events: EventRow
  sessions: Session
  users: UserUse
  errors: ErrorUse
  tools: ToolUse
  'tools/order': ToolStep
}

/** One tool right after another in a trace. */
export interface ToolStep {
  /** Null: the start of the trace. */
  before: string | null
  /** Null: the end of the trace. */
  after: string | null
  count: number
  traces: number
}

/** The server gives no more than this, so that nobody pages through millions. */
const MOST = 10_000

const loadPage = <What extends keyof Lists>(teamId: number, what: What, filters: ListFilters, offset: number, limit = PAGE, signal?: AbortSignal) =>
  request<Rows<Lists[What]>>('GET', projectPath(teamId, `ai/${what}/`), {
    query: { ...filters, limit, offset },
    ...(signal && { signal }),
  })

/** A list that goes on when somebody scrolls to its end. */
export function useAiList<What extends keyof Lists>(teamId: number, what: What, filters: ListFilters): Pages<Lists[What]> {
  const list = useInfiniteQuery({
    queryKey: ['ai', teamId, 'list', what, filters],
    queryFn: ({ pageParam, signal }) => loadPage(teamId, what, filters, pageParam, PAGE, signal),
    initialPageParam: 0,
    getNextPageParam: ({ has_more }, _, offset) => (has_more && offset + PAGE <= MOST ? offset + PAGE : null),
    refetchOnWindowFocus: false,
  })
  const rows = useMemo(() => list.data?.pages.flatMap(({ results }) => results), [list.data])
  return {
    rows,
    error: list.isFetchNextPageError ? null : list.error,
    refetch: () => void list.refetch(),
    more: {
      hasMore: list.hasNextPage,
      isLoading: list.isFetchingNextPage,
      error: list.isFetchNextPageError ? list.error : null,
      load: () => void list.fetchNextPage(),
    },
  }
}

/** All rows of a list for a file, up to the most that the server gives. */
export async function wholeList<What extends keyof Lists>(teamId: number, what: What, filters: ListFilters): Promise<Lists[What][]> {
  const rows: Lists[What][] = []
  for (let offset = 0; offset <= MOST; offset += 200) {
    const page = await loadPage(teamId, what, filters, offset, 200)
    rows.push(...page.results)
    if (!page.has_more) break
  }
  return rows
}

export interface Preview {
  id: string
  /** What was said last by a person, and the answer. Cut. */
  input: string
  output: string
}

const previewsQuery = (teamId: number, kind: 'traces' | 'events', ids: string[], length: number) =>
  queryOptions({
    ...load<{ results: Preview[] }>(teamId, 'previews/', { [kind]: JSON.stringify(ids), length }),
    // What was said does not change, only a trace that still goes on.
    staleTime: 5 * 60_000,
    retry: false,
  })

/** What the rows of a list are about, by id. Comes after the list, which does not wait for it. */
export function usePreviews(teamId: number, kind: 'traces' | 'events', ids: readonly string[], length = 200, enabled = true) {
  const parts: string[][] = []
  for (let start = 0; start < ids.length; start += PAGE) parts.push(ids.slice(start, start + PAGE))
  return useQueries({
    queries: parts.map((part) => ({ ...previewsQuery(teamId, kind, part, length), enabled })),
    combine: (all) => ({
      isPending: enabled && all.some(({ isPending }) => isPending),
      byId: new Map(all.flatMap(({ data }) => data?.results ?? []).map((one) => [one.id, one])),
    }),
  })
}

export const saidAboutQuery = (teamId: number, trace_id: string, event: '$ai_feedback' | '$ai_metric') =>
  load<Rows<EventRow>>(teamId, 'events/', { date_from: 'all', trace_id, event, limit: PAGE })

export const traceQuery = (teamId: number, id: string) =>
  load<TraceDetail>(teamId, `traces/${encodeURIComponent(id)}/`)

export const eventQuery = (teamId: number, uuid: string) => load<EventDetail>(teamId, `events/${uuid}/`)

export interface PromptAuthor {
  id: number
  first_name: string
  email: string
}

export interface Prompt {
  id: string
  name: string
  /** Text, or a list of messages. */
  prompt: unknown
  config: Record<string, unknown> | null
  version: number
  latest_version: number
  version_count: number
  /** In a list: the first 160 characters. */
  prompt_preview?: string
  is_latest: boolean
  version_description: string | null
  labels: string[]
  /** Of all versions. */
  all_labels: { name: string; version: number }[]
  created_by: PromptAuthor | null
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

export interface PromptFilters {
  search?: string | undefined
  /** Id of a user. */
  created_by?: number | undefined
}

export const promptsQuery = (teamId: number, filters: PromptFilters = {}) =>
  queryOptions({
    queryKey: ['ai-prompts', teamId, 'list', filters],
    queryFn: ({ signal }) =>
      request<{ count: number; results: Prompt[] }>('GET', projectPath(teamId, 'llm_prompts/'), { query: { content: 'preview', ...filters }, signal }),
  })

export interface ArchivedPrompt {
  name: string
  prompt_preview: string
  version: number
  version_count: number
  created_by: PromptAuthor | null
  created_at: string
  archived_at: string
  /** Not if there is a prompt with this name again. */
  can_restore: boolean
}

export const archivedPromptsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['ai-prompts', teamId, 'archived'],
    queryFn: ({ signal }) => request<ArchivedPrompt[]>('GET', projectPath(teamId, 'llm_prompts/archived/'), { signal }),
  })

export const restorePrompt = (teamId: number, name: string) => request<Prompt>('POST', promptPath(teamId, name, 'restore/'))

export const duplicatePrompt = (teamId: number, name: string, new_name: string) =>
  request<Prompt>('POST', promptPath(teamId, name, 'duplicate/'), { body: { new_name } })

export const promptQuery = (teamId: number, name: string) =>
  queryOptions({
    queryKey: ['ai-prompts', teamId, 'one', name],
    queryFn: ({ signal }) =>
      request<PromptDetail>('GET', projectPath(teamId, `llm_prompts/resolve/name/${encodeURIComponent(name)}/`), { signal }),
  })

export const createPrompt = (teamId: number, body: { name: string; prompt: unknown; config?: unknown }) =>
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

/** Archives, and gives the way back: with the labels, which the server drops. */
export async function archiveWithUndo(teamId: number, name: string): Promise<() => Promise<void>> {
  const { labels } = await request<PromptDetail>('GET', projectPath(teamId, `llm_prompts/resolve/name/${encodeURIComponent(name)}/`))
  await archivePrompt(teamId, name)
  return async () => {
    await restorePrompt(teamId, name)
    for (const { name: label, version } of labels) await setPromptLabel(teamId, name, label, version)
  }
}

/** The dashboard that people can change has this tag, so that everybody finds the same one. */
const TAG = 'ai-observability'

export interface OwnTile {
  name: string
  query: QueryNode
}

/** The project's own dashboard of AI numbers. The first time it is made of these tiles. */
export async function ownDashboard(teamId: number, tiles: readonly OwnTile[]): Promise<number> {
  const all = await request<{ results: { id: number; tags: string[] }[] }>('GET', projectPath(teamId, 'dashboards/'), { query: { limit: 1000 } })
  const known = all.results.find(({ tags }) => tags.includes(TAG))
  if (known) return known.id
  const template = {
    template_name: 'AI observability',
    dashboard_description: 'Made from the page “AI observability”.',
    tiles: tiles.map(({ name, query }, index) => ({
      type: 'INSIGHT',
      name,
      description: '',
      query,
      layouts: { sm: { x: (index % 2) * 6, y: Math.floor(index / 2) * 5, w: 6, h: 5 } },
    })),
  }
  const made = await request<{ id: number }>('POST', projectPath(teamId, 'dashboards/create_from_template_json/'), { body: { template, name: 'AI observability' } })
  await request('PATCH', projectPath(teamId, `dashboards/${made.id}/`), { body: { tags: [TAG] } })
  return made.id
}
