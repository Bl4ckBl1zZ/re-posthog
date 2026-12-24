import { infiniteQueryOptions, keepPreviousData, type QueryClient, queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'
import type { DateRange } from '@/lib/date-range'

export const STATUSES = ['active', 'resolved', 'suppressed'] as const
export type Status = (typeof STATUSES)[number]
export const SEVERITIES = ['critical', 'high', 'medium', 'low'] as const
export type Severity = (typeof SEVERITIES)[number]
export const ORDERS = ['last_seen', 'first_seen', 'occurrences', 'users', 'sessions', 'severity'] as const
export type Order = (typeof ORDERS)[number]

/** `id` is the `user_id` of a member. */
export interface Assignee {
  type: string
  id: number
}

export interface Issue {
  id: string
  name: string
  description: string
  status: Status
  severity: Severity | null
  assignee: Assignee | null
  first_seen: string
  resolved_at: string | null
  tags: string[]
}

/** A ticket in another tool. */
export interface IssueLink {
  id: string
  url: string
  created_at: string
}

export interface IssueDetail extends Issue {
  fingerprints: { fingerprint: string; first_seen: string }[]
  links: IssueLink[]
}

export interface Numbers {
  occurrences: number
  users: number
  sessions: number
  volume_buckets: { label: string; value: number }[]
}

export interface ListedIssue extends Issue {
  last_seen: string
  library: string | null
  source: string | null
  function: string | null
  aggregations: Numbers
}

export interface IssueNumbers extends Numbers {
  last_seen: string | null
  breakdowns: Record<string, { value: string; count: number }[]>
}

export interface Frame {
  raw_id: string
  mangled_name: string
  line?: number
  column?: number
  source?: string
  module?: string
  in_app: boolean
  resolved_name?: string
  lang: string
  resolved: boolean
  resolve_failure?: string
}

export interface Exception {
  type: string
  value: string
  mechanism?: { handled?: boolean } | null
  stacktrace?: { type: string; frames?: Frame[] } | null
}

export interface CodeLine {
  number: number
  line: string
}

export interface CodeContext {
  before: CodeLine[]
  line: CodeLine
  after: CodeLine[]
}

export interface IssueEvent {
  uuid: string
  timestamp: string
  distinct_id: string
  person_id: string | null
  session_id: string | null
  has_recording: boolean
  properties: Record<string, unknown>
}

/** Conditions of which one is enough. */
export interface AnyOf {
  type: 'OR'
  values: readonly PropertyFilter[]
}

/** What a page looks at. */
export interface Scope {
  date_range: DateRange
  filters: readonly PropertyFilter[] | AnyOf
  filter_test_accounts: boolean
}

/** What the page of one issue looks at. */
export interface IssueScope extends Scope {
  /** Text of the exception, the address, or the email address of the person. */
  search: string
}

export interface ListQuery extends Scope {
  status: Status | null
  severity: Severity | null
  tag: string | null
  assignee: number | null
  search: string
  /** Issues that somebody has hidden from the list. */
  exclude?: readonly string[]
  order_by: Order
  ascending: boolean
}

const path = (teamId: number, rest: string) => projectPath(teamId, `error_tracking/${rest}`)
const key = (teamId: number, ...rest: unknown[]) => ['errors', teamId, ...rest] as const
/** After any change of issues. */
export const refreshIssues = (client: QueryClient, teamId: number) =>
  client.invalidateQueries({ queryKey: key(teamId, 'issues') })

// --- Issues --------------------------------------------------------------------------

const PAGE = 50

interface IssuesPage {
  count: number
  results: ListedIssue[]
}
export const listIssues = (teamId: number, query: ListQuery, limit: number, offset: number, signal: AbortSignal) =>
  request<IssuesPage>('POST', path(teamId, 'issues/query'), { body: { ...query, limit, offset }, signal })

export const issuesQuery = (teamId: number, query: ListQuery) =>
  infiniteQueryOptions({
    queryKey: key(teamId, 'issues', 'list', query),
    queryFn: ({ pageParam, signal }) => listIssues(teamId, query, PAGE, pageParam, signal),
    initialPageParam: 0,
    getNextPageParam: ({ count }, _, offset) => (offset + PAGE < count ? offset + PAGE : null),
    placeholderData: keepPreviousData,
  })

export const issueQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: key(teamId, 'issues', 'one', id),
    queryFn: ({ signal }) => request<IssueDetail>('GET', path(teamId, `issues/${encodeURIComponent(id)}`), { signal }),
  })

export const numbersQuery = (teamId: number, id: string, scope: IssueScope) =>
  queryOptions({
    queryKey: key(teamId, 'issues', 'numbers', id, scope),
    queryFn: ({ signal }) =>
      request<IssueNumbers>('POST', path(teamId, `issues/${id}/numbers`), { body: { ...scope, buckets: 60 }, signal }),
    placeholderData: keepPreviousData,
  })

const EVENTS = 20

interface EventsPage {
  results: IssueEvent[]
  has_more: boolean
}

export const eventsQuery = (teamId: number, id: string, scope: IssueScope, withRecording = false) =>
  infiniteQueryOptions({
    queryKey: key(teamId, 'issues', 'events', id, scope, withRecording),
    queryFn: ({ pageParam, signal }) =>
      request<EventsPage>('POST', path(teamId, `issues/${id}/events`), {
        body: { ...scope, with_recording: withRecording, limit: EVENTS, offset: pageParam },
        signal,
      }),
    initialPageParam: 0,
    getNextPageParam: ({ has_more }, _, offset) => (has_more ? offset + EVENTS : null),
  })

/** The exception that an address names. Null if it is gone. `at` is its time, which makes it quick to find. */
export const eventQuery = (teamId: number, id: string, uuid: string, at: string | undefined) =>
  queryOptions({
    queryKey: key(teamId, 'issues', 'event', id, uuid),
    queryFn: async ({ signal }) => {
      const time = at === undefined ? Number.NaN : Date.parse(at)
      const near = (minutes: number) => new Date(time + minutes * 60_000).toISOString()
      const date_range = Number.isNaN(time) ? { date_from: 'all' } : { date_from: near(-1), date_to: near(1) }
      const { results } = await request<EventsPage>('POST', path(teamId, `issues/${id}/events`), {
        body: { date_range, uuid, limit: 1 },
        signal,
      })
      return results[0] ?? null
    },
    staleTime: Infinity,
  })

/** `null` stands for exceptions without the property. */
export interface ValueCount {
  value: string | null
  count: number
}

export const breakdownQuery = (teamId: number, id: string, scope: IssueScope, property: string, limit: number) =>
  queryOptions({
    queryKey: key(teamId, 'issues', 'breakdown', id, scope, property, limit),
    queryFn: ({ signal }) =>
      request<{ total: number; results: ValueCount[] }>('POST', path(teamId, `issues/${id}/breakdown`), {
        body: { ...scope, property, limit },
        signal,
      }),
    placeholderData: keepPreviousData,
  })

export const framesQuery = (teamId: number, rawIds: readonly string[]) =>
  queryOptions({
    queryKey: key(teamId, 'frames', rawIds),
    queryFn: async ({ signal }) => {
      const { results } = await request<{ results: { raw_id: string; context: CodeContext | null }[] }>(
        'POST',
        path(teamId, 'stack_frames/batch_get'),
        { body: { raw_ids: rawIds }, signal },
      )
      return new Map(results.map(({ raw_id, context }) => [raw_id, context]))
    },
    enabled: rawIds.length > 0,
    staleTime: Infinity,
  })

export type IssueChange = { status: Status } | { severity: Severity | null } | { assignee: Assignee | null }

/** Tags that issues have or that rules give. */
export const tagsQuery = (teamId: number) =>
  queryOptions({
    queryKey: key(teamId, 'issues', 'tags'),
    queryFn: async ({ signal }) => (await request<{ results: string[] }>('GET', path(teamId, 'tags'), { signal })).results,
  })

export const tagIssue = (teamId: number, id: string, action: 'add_tag' | 'remove_tag', tag: string) =>
  request<unknown>('POST', path(teamId, 'issues/bulk'), { body: { action, ids: [id], tag } })

/** One way for one issue and for many. */
export const changeIssues = (teamId: number, ids: readonly string[], change: IssueChange) =>
  request<unknown>('POST', path(teamId, 'issues/bulk'), {
    body: { ...change, ids, action: 'status' in change ? 'set_status' : 'severity' in change ? 'set_severity' : 'assign' },
  })

export const renameIssue = (teamId: number, id: string, body: { name?: string; description?: string }) =>
  request<IssueDetail>('PATCH', path(teamId, `issues/${id}`), { body })

export const mergeIssues = (teamId: number, into: string, ids: readonly string[]) =>
  request<IssueDetail>('POST', path(teamId, `issues/${into}/merge`), { body: { ids } })

export const splitIssue = (teamId: number, id: string, fingerprints: readonly string[]) =>
  request<{ new_issue_ids: string[] }>('POST', path(teamId, `issues/${id}/split`), { body: { fingerprints } })

export const addLink = (teamId: number, id: string, url: string) =>
  request<IssueDetail>('POST', path(teamId, `issues/${id}/links`), { body: { url } })

export const removeLink = (teamId: number, id: string, link: string) =>
  request<IssueDetail>('DELETE', path(teamId, `issues/${id}/links/${link}`))

// --- Rules ---------------------------------------------------------------------------

export const RULE_KINDS = ['grouping_rules', 'assignment_rules', 'severity_rules', 'tag_rules', 'suppression_rules'] as const
export type RuleKind = (typeof RULE_KINDS)[number]

export interface RuleFilters {
  type: 'AND' | 'OR'
  values: PropertyFilter[]
}

export interface Rule {
  id: string
  /** Rules from PostHog can have groups inside of the group. */
  filters: { type?: string; values?: unknown[] }
  description: string
  assignee: Assignee | null
  /** Share of the events that a suppression rule drops, from 0 to 1. */
  sampling_rate: number
  severity: Severity | null
  tag: string | null
  order_key: number
  created_at: string
  updated_at: string
}

export interface RuleBody {
  filters: RuleFilters
  description: string
  assignee?: Assignee | null
  sampling_rate?: number
  severity?: Severity
  tag?: string
}

export const rulesQuery = (teamId: number, kind: RuleKind) =>
  queryOptions({
    queryKey: key(teamId, 'rules', kind),
    queryFn: async ({ signal }) =>
      (await request<{ results: Rule[] }>('GET', path(teamId, `rules/${kind}`), { signal })).results,
  })

export const saveRule = (teamId: number, kind: RuleKind, id: string | null, body: RuleBody) =>
  id === null
    ? request<Rule>('POST', path(teamId, `rules/${kind}`), { body })
    : request<Rule>('PATCH', path(teamId, `rules/${kind}/${id}`), { body })

export const deleteRule = (teamId: number, kind: RuleKind, id: string) =>
  request<undefined>('DELETE', path(teamId, `rules/${kind}/${id}`))

export const deleteRules = (teamId: number, kind: RuleKind, ids: readonly string[]) =>
  request<unknown>('POST', path(teamId, `rules/${kind}/bulk_delete`), { body: { ids } })

/** Counts the stored exceptions that these filters fit. */
export const testRule = (teamId: number, kind: RuleKind, filters: RuleFilters, date_from: string) =>
  request<{ exceptions: number; issues: number }>('POST', path(teamId, `rules/${kind}/test`), {
    body: { filters, date_range: { date_from } },
  })

export const orderRules = (teamId: number, kind: RuleKind, ids: readonly string[]) =>
  request<unknown>('PATCH', path(teamId, `rules/${kind}/reorder`), {
    body: { orders: Object.fromEntries(ids.map((id, index) => [id, index])) },
  })

/** When an issue counts as spiking. */
export interface SpikeSettings {
  multiplier: number
  threshold: number
  snooze_duration_minutes: number
}

export const spikesQuery = (teamId: number) =>
  queryOptions({
    queryKey: key(teamId, 'spikes'),
    queryFn: ({ signal }) => request<SpikeSettings>('GET', path(teamId, 'spike_detection_config'), { signal }),
  })

export const saveSpikes = (teamId: number, body: SpikeSettings) =>
  request<SpikeSettings>('PATCH', path(teamId, 'spike_detection_config'), { body })

export interface SpikeEvent {
  id: string
  issue_id: string
  issue_name: string
  detected_at: string
  /** The usual number in five minutes. */
  computed_baseline: number
  current_bucket_value: number
}

export const spikeEventsQuery = (teamId: number) =>
  queryOptions({
    queryKey: key(teamId, 'spike_events'),
    queryFn: async ({ signal }) =>
      (await request<{ results: SpikeEvent[] }>('GET', path(teamId, 'spike_events'), { signal })).results,
  })

// --- Source maps ---------------------------------------------------------------------

export interface SymbolSet {
  id: string
  ref: string
  created_at: string
  last_used: string
  has_uploaded_file: boolean
  failure_reason: string | null
  release_version: string | null
  release_project: string | null
}

const SETS = 100
export const SET_STATES = ['valid', 'invalid', 'all'] as const
export type SetState = (typeof SET_STATES)[number]
export const SET_ORDERS = ['-created_at', 'created_at', '-last_used', 'last_used'] as const
export type SetOrder = (typeof SET_ORDERS)[number]

export const symbolSetsKey = (teamId: number) => key(teamId, 'symbol_sets')

export const symbolSetsQuery = (teamId: number, search: string, status: SetState = 'all', order_by: SetOrder = '-created_at') =>
  infiniteQueryOptions({
    queryKey: [...symbolSetsKey(teamId), search, status, order_by],
    queryFn: ({ pageParam, signal }) =>
      request<{ count: number; results: SymbolSet[] }>('GET', path(teamId, 'symbol_sets'), {
        query: { search, status, order_by, limit: SETS, offset: pageParam },
        signal,
      }),
    initialPageParam: 0,
    getNextPageParam: ({ count }, _, offset) => (offset + SETS < count ? offset + SETS : null),
    placeholderData: keepPreviousData,
  })

export const deleteSymbolSets = (teamId: number, ids: readonly string[]) =>
  request<unknown>('POST', path(teamId, 'symbol_sets/bulk_delete'), { body: { ids } })

export const symbolSetFile = (teamId: number, id: string) =>
  request<{ url: string }>('GET', path(teamId, `symbol_sets/${id}/download`))

// --- Releases ------------------------------------------------------------------------

export interface Release {
  id: string
  hash_id: string
  created_at: string
  version: string
  project: string
  /** `git` is what `posthog-cli` knows of the commit. Anything can be in it. */
  metadata: { git?: { commit_id?: unknown; branch?: unknown; repo_name?: unknown; remote_url?: unknown } | null } | null
}

const RELEASES = 100

export const releasesQuery = (teamId: number) =>
  infiniteQueryOptions({
    queryKey: key(teamId, 'releases'),
    queryFn: ({ pageParam, signal }) =>
      request<{ count: number; results: Release[] }>('GET', path(teamId, 'releases'), {
        query: { limit: RELEASES, offset: pageParam },
        signal,
      }),
    initialPageParam: 0,
    getNextPageParam: ({ count }, _, offset) => (offset + RELEASES < count ? offset + RELEASES : null),
  })
