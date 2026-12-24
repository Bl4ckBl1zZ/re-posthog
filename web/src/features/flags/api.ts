import { queryOptions, useQuery } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'

export interface Condition {
  properties: PropertyFilter[]
  /** `null` is everybody who fits. */
  rollout_percentage: number | null
  /** Everybody who fits gets this variant. */
  variant?: string | null
  description?: string | null
  aggregation_group_type_index?: number | null
  /** Kept as they are: names of this app do not cover them. */
  [other: string]: unknown
}

export interface Variant {
  key: string
  name?: string | null
  rollout_percentage: number
}

/** PostHog's stored format. SDKs read it too. */
export interface FlagFilters {
  /** In a list, instead of everything else. */
  $too_large_to_show?: true
  groups?: Condition[]
  multivariate?: { variants: Variant[] } | null
  /** JSON texts by variant, or under `true` for a flag without variants. */
  payloads?: Record<string, unknown> | null
  aggregation_group_type_index?: number | null
  /** On for everybody who joined an early access feature. */
  feature_enrollment?: boolean | null
  /** The first condition that fits decides, also when its share leaves somebody out. */
  early_exit?: boolean | null
  /** The old form of `feature_enrollment`. */
  super_groups?: Condition[] | null
  holdout?: { id: number; exclusion_percentage: number } | null
}

export interface Person {
  id?: number
  first_name: string
  email: string
}

export type Runtime = 'all' | 'client' | 'server'
export type Bucketing = 'distinct_id' | 'device_id'

export interface FeatureFlag {
  id: number
  key: string
  name: string
  filters: FlagFilters | null
  /** The server cannot read what is stored. */
  broken: boolean
  active: boolean
  archived: boolean
  deleted: boolean
  version: number
  created_by: Person | null
  created_at: string
  updated_at: string
  ensure_experience_continuity: boolean
  evaluation_runtime: Runtime
  bucketing_identifier: Bucketing
  tags: string[]
  is_remote_configuration: boolean
  has_encrypted_payloads: boolean
  status: 'ACTIVE' | 'STALE' | 'ARCHIVED' | 'DELETED'
  can_edit: boolean
  experiment_set_metadata: { id: number; name: string; running?: boolean }[]
  /** Those that show only to people with this flag. */
  surveys?: { id: string; name: string }[]
  features: { id: string; name: string; stage: Stage }[]
}

export type FlagChange = Partial<
  Pick<
    FeatureFlag,
    | 'key'
    | 'name'
    | 'filters'
    | 'active'
    | 'archived'
    | 'deleted'
    | 'ensure_experience_continuity'
    | 'evaluation_runtime'
    | 'bucketing_identifier'
    | 'tags'
    | 'is_remote_configuration'
    | 'has_encrypted_payloads'
  >
> & { version?: number; original_flag?: FeatureFlag }

const flagsPath = (teamId: number, rest = '') => projectPath(teamId, `feature_flags/${rest}`)

/** Everything about the flags of a project is below this key. */
export const flagsKey = (teamId: number) => ['flags', teamId] as const
export const flagKey = (teamId: number, id: number) => [...flagsKey(teamId), 'one', id] as const
export { flagsPath }

export function useFlag(teamId: number, id: number) {
  return useQuery({
    queryKey: flagKey(teamId, id),
    queryFn: ({ signal }) => request<FeatureFlag>('GET', flagsPath(teamId, `${id}/`), { signal }),
  })
}

/** Names of tags, creators and the like for the filters of the list. */
export interface FlagsQuery {
  search?: string | undefined
  type?: string | undefined
  active?: string | undefined
  archived?: boolean | undefined
  deleted?: boolean | undefined
  created_by_id?: string | undefined
  tags?: string | undefined
  excluded_tags?: string | undefined
  evaluation_runtime?: string | undefined
}
/** Ids of all flags that a list is about, also of those on other pages. */
export const matchingIds = (teamId: number, query: FlagsQuery) =>
  request<{ ids: number[]; total: number }>('GET', flagsPath(teamId, 'matching_ids/'), { query: { ...query } })

export interface ManyChanged {
  changed: { id: number; key: string }[]
  failed: { id: number; key: string | null; reason: string }[]
}
// Two of the answers have the names of PostHog.
type Tagged = { updated: ManyChanged['changed']; skipped: ManyChanged['failed'] }
type Deleted = { deleted: ManyChanged['changed']; errors: ManyChanged['failed'] }
export const tagFlags = (teamId: number, body: { ids: number[]; action: 'add' | 'remove' | 'set'; tags: string[] }): Promise<ManyChanged> =>
  request<Tagged>('POST', flagsPath(teamId, 'bulk_update_tags/'), { body }).then(({ updated, skipped }) => ({ changed: updated, failed: skipped }))
export const archiveFlags = (teamId: number, ids: number[]) =>
  request<ManyChanged>('POST', flagsPath(teamId, 'bulk_archive/'), { body: { ids } })
export const deleteFlags = (teamId: number, ids: number[]): Promise<ManyChanged> =>
  request<Deleted>('POST', flagsPath(teamId, 'bulk_delete/'), { body: { ids } }).then(({ deleted, errors }) => ({ changed: deleted, failed: errors }))

/** The flag with this key, if there is one. Capitals do not count. */
export function useFlagWithKey(teamId: number, key: string) {
  return useQuery({
    queryKey: [...flagsKey(teamId), 'key', key],
    queryFn: async ({ signal }) => {
      // An archived one keeps its key, and is not in the usual list.
      const ask = (archived: boolean) =>
        request<Page<FeatureFlag>>('GET', flagsPath(teamId), { query: { key, archived, limit: 5 }, signal })
      const [open, archived] = await Promise.all([ask(false), ask(true)])
      return [...open.results, ...archived.results][0] ?? null
    },
    enabled: key !== '',
    staleTime: 30_000,
  })
}

export interface DependentFlag {
  id: number
  key: string
  name: string
  active: boolean
}
/** Flags whose conditions ask for this one. */
export function useDependentFlags(teamId: number, id: number | undefined, enabled = true) {
  return useQuery({
    queryKey: [...flagsKey(teamId), 'dependents', id],
    queryFn: ({ signal }) => request<DependentFlag[]>('GET', flagsPath(teamId, `${id}/dependent_flags/`), { signal }),
    enabled: enabled && id !== undefined,
  })
}

/** Brings back who got what in an earlier version. */
export const restoreVersion = (teamId: number, id: number, version: number) =>
  request<FeatureFlag>('POST', flagsPath(teamId, `${id}/restore_version/`), { body: { version } })

/** A flag as it is in one project. */
export interface FlagThere {
  id: number
  team_id: number
  key: string
  name: string
  active: boolean
  archived: boolean
  filters: FlagFilters | null
  created_by: Person | null
  created_at: string
  updated_at: string
}
export interface Across {
  /** The own one comes first. */
  projects: { id: number; name: string }[]
  flags: FlagThere[]
}
/** Flags with these keys in all projects that this person may see. */
export const acrossQuery = (teamId: number, keys: string[]) =>
  queryOptions({
    queryKey: [...flagsKey(teamId), 'across', keys],
    queryFn: ({ signal }) =>
      request<Across>('GET', flagsPath(teamId, 'across_projects/'), { query: { keys: JSON.stringify(keys) }, signal }),
    enabled: keys.length > 0,
  })

export const createFlag = (teamId: number, body: FlagChange) =>
  request<FeatureFlag>('POST', flagsPath(teamId), { body })
export const updateFlag = (teamId: number, id: number, body: FlagChange) =>
  request<FeatureFlag>('PATCH', flagsPath(teamId, `${id}/`), { body })

export interface CopyResult {
  success: { id: number; team_id: number; updated_existing: boolean; flag_dependency_warnings: string[] }[]
  failed: { project_id: number; error_message: string }[]
}
export interface CopyInput {
  target_project_ids: number[]
  disable_copied_flag: boolean
  copy_schedule: boolean
  /** Also the flags that its conditions ask for. */
  copy_dependencies?: boolean
}
export const copyFlag = (teamId: number, id: number, body: CopyInput) =>
  request<CopyResult>('POST', flagsPath(teamId, `${id}/copy/`), { body })

/** How many people or groups a condition fits. */
export function useReach(teamId: number, condition: { properties: PropertyFilter[] }, groupType: number | null) {
  return useQuery({
    queryKey: [...flagsKey(teamId), 'reach', groupType, condition],
    queryFn: ({ signal }) =>
      request<{ affected: number; total: number }>('POST', flagsPath(teamId, 'user_blast_radius/'), {
        body: { condition, group_type_index: groupType },
        signal,
      }),
    staleTime: 60_000,
    retry: false,
  })
}

/** Up to 100 of those that a condition fits. */
export const listReached = (teamId: number, condition: { properties: PropertyFilter[] }, groupType: number | null, signal: AbortSignal) =>
  request<{ people?: { id: string; distinct_id: string; properties: Record<string, unknown> }[] }>(
    'POST',
    flagsPath(teamId, 'user_blast_radius/'),
    { body: { condition, group_type_index: groupType, with_people: true }, signal },
  )

export interface TestResult {
  result: string | boolean
  reason: string
  reason_description: string | null
  condition_index: number | null
  payload: unknown
  person_properties: Record<string, unknown>
  /** `matches` has one answer for each property. Null: nobody looked at it. */
  conditions?: { index: number; reason: string; condition: Condition; matches: (boolean | null)[] }[]
}
export interface TestInput {
  distinct_id: string
  groups: Record<string, string>
  /** A time in the past. */
  timestamp?: string
}
export const testFlag = (teamId: number, id: number, body: TestInput) =>
  request<TestResult>('POST', flagsPath(teamId, `${id}/test_evaluation/`), { body })

export interface Activity {
  id: string
  user: Person | null
  activity: 'created' | 'updated' | 'deleted' | 'restored'
  /** Values are there when the server has kept the version. */
  detail: { name: string; version?: number; changes?: { field: string; before?: unknown; after?: unknown }[] }
  item_id?: string
  created_at: string
}
export interface ActivityPage {
  results: Activity[]
  next: string | null
  previous: string | null
  total_count: number
}

export type SchedulePayload =
  | { operation: 'update_status'; value: boolean }
  | { operation: 'add_release_condition'; value: { groups: Condition[] } }
  | { operation: 'update_variants'; value: { variants: Variant[]; payloads?: Record<string, unknown> } }

export interface ScheduledChange {
  id: number
  record_id: string
  payload: SchedulePayload
  scheduled_at: string
  executed_at: string | null
  failure_reason: string | null
  created_by: Person | null
  /** False with an interval or a cron expression: paused. */
  is_recurring: boolean
  recurrence_interval: Interval | null
  cron_expression: string | null
  /** Of the cron expression. */
  timezone: string | null
  end_date: string | null
  last_executed_at: string | null
}
export type Interval = 'daily' | 'weekly' | 'monthly' | 'yearly'
export type NewScheduledChange = Pick<ScheduledChange, 'payload' | 'scheduled_at'> &
  Partial<Pick<ScheduledChange, 'is_recurring' | 'recurrence_interval' | 'cron_expression' | 'end_date'>>
const schedulePath = (teamId: number, rest = '') => projectPath(teamId, `scheduled_changes/${rest}`)
export const scheduleKey = (teamId: number, id: number) => [...flagKey(teamId, id), 'schedule'] as const
export const listSchedule = (teamId: number, id: number, signal: AbortSignal) =>
  request<Page<ScheduledChange>>('GET', schedulePath(teamId), {
    query: { model_name: 'FeatureFlag', record_id: id, limit: 500 },
    signal,
  })
export const createSchedule = (teamId: number, id: number, body: NewScheduledChange) =>
  request<ScheduledChange>('POST', schedulePath(teamId), {
    body: { ...body, record_id: String(id), model_name: 'FeatureFlag' },
  })
export const updateSchedule = (teamId: number, id: number, body: Partial<NewScheduledChange>) =>
  request<ScheduledChange>('PATCH', schedulePath(teamId, `${id}/`), { body })
export const deleteSchedule = (teamId: number, id: number) =>
  request<undefined>('DELETE', schedulePath(teamId, `${id}/`))

export type Stage = 'draft' | 'concept' | 'alpha' | 'beta' | 'general-availability' | 'archived'

export interface EarlyAccessFeature {
  id: string
  name: string
  description: string
  stage: Stage
  documentation_url: string
  image_url: string
  payload: Record<string, unknown>
  assignee?: { type: 'user'; id: number } | null
  feature_flag: { id: number; key: string; name: string; active: boolean } | null
  created_by: Person | null
  created_at: string
}
export type EarlyAccessInput = Partial<Pick<EarlyAccessFeature, 'name' | 'description' | 'stage' | 'documentation_url' | 'image_url' | 'payload' | 'assignee'>> & {
  feature_flag_id?: number
  rollout_to_all?: boolean
}
export const earlyPath = (teamId: number, rest = '') => projectPath(teamId, `early_access_feature/${rest}`)
export const earlyKey = (teamId: number) => ['early-access', teamId] as const
export const createEarly = (teamId: number, body: EarlyAccessInput) =>
  request<EarlyAccessFeature>('POST', earlyPath(teamId), { body })
export const updateEarly = (teamId: number, id: string, body: EarlyAccessInput) =>
  request<EarlyAccessFeature>('PATCH', earlyPath(teamId, `${id}/`), { body })
export const deleteEarly = (teamId: number, id: string) =>
  request<undefined>('DELETE', earlyPath(teamId, `${id}/`))
/** Brings back one that was deleted. */
export const restoreEarly = (teamId: number, id: string) =>
  request<EarlyAccessFeature>('POST', earlyPath(teamId, `${id}/restore/`))
