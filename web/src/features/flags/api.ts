import { useQuery } from '@tanstack/react-query'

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
  /** The old form of `feature_enrollment`. */
  super_groups?: Condition[] | null
  holdout?: { id: number; exclusion_percentage: number } | null
}

export interface Person {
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
  experiment_set_metadata: { id: number; name: string }[]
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

export const createFlag = (teamId: number, body: FlagChange) =>
  request<FeatureFlag>('POST', flagsPath(teamId), { body })
export const updateFlag = (teamId: number, id: number, body: FlagChange) =>
  request<FeatureFlag>('PATCH', flagsPath(teamId, `${id}/`), { body })

export interface CopyResult {
  success: { id: number; team_id: number; updated_existing: boolean; flag_dependency_warnings: string[] }[]
  failed: { project_id: number; error_message: string }[]
}
export const copyFlag = (teamId: number, id: number, body: { target_project_ids: number[]; disable_copied_flag: boolean; copy_schedule: boolean }) =>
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

export interface TestResult {
  result: string | boolean
  reason: string
  reason_description: string | null
  condition_index: number | null
  payload: unknown
  person_properties: Record<string, unknown>
}
export const testFlag = (teamId: number, id: number, body: { distinct_id: string; groups: Record<string, string> }) =>
  request<TestResult>('POST', flagsPath(teamId, `${id}/test_evaluation/`), { body })

export interface Activity {
  id: string
  user: Person | null
  activity: 'created' | 'updated' | 'deleted' | 'restored'
  detail: { name: string; changes?: { field: string }[] }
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
export const repeatSchedule = (teamId: number, id: number, is_recurring: boolean) =>
  request<ScheduledChange>('PATCH', schedulePath(teamId, `${id}/`), { body: { is_recurring } })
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
  feature_flag: { id: number; key: string; name: string; active: boolean } | null
  created_by: Person | null
  created_at: string
}
export type EarlyAccessInput = Partial<Pick<EarlyAccessFeature, 'name' | 'description' | 'stage' | 'documentation_url' | 'image_url'>> & {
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
