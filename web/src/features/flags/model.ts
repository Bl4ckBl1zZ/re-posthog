import { describeFilter, isComplete } from '@/components/property-filter'
import { plural } from '@/lib/format'

import type { Bucketing, Condition, FeatureFlag, FlagChange, FlagFilters, Runtime, Variant } from './api'

export type Kind = 'boolean' | 'variants' | 'config'

/** What the form edits. Payloads are texts, because half-typed JSON must stay. */
export interface FlagForm {
  key: string
  name: string
  tags: string[]
  active: boolean
  kind: Kind
  /** Index of the kind of group that the flag is for. `null` is persons. */
  groupType: number | null
  conditions: Condition[]
  variants: (Variant & { payload: string })[]
  /** For everybody who has the flag, when there are no variants. */
  payload: string
  encrypted: boolean
  enrollment: boolean
  persist: boolean
  runtime: Runtime
  bucketing: Bucketing
}

/** What the server shows instead of an encrypted payload. Sent back, it means "unchanged". */
export const HIDDEN = '"********* (encrypted)"'

export const everybody = (): Condition => ({ properties: [], rollout_percentage: 100, variant: null })

export const newForm = (): FlagForm => ({
  key: '',
  name: '',
  tags: [],
  active: true,
  kind: 'boolean',
  groupType: null,
  conditions: [{ properties: [], rollout_percentage: 0, variant: null }],
  variants: [
    { key: 'control', name: '', rollout_percentage: 50, payload: '' },
    { key: 'test', name: '', rollout_percentage: 50, payload: '' },
  ],
  payload: '',
  encrypted: false,
  enrollment: false,
  persist: false,
  runtime: 'all',
  bucketing: 'distinct_id',
})

const payloadText = (value: unknown): string =>
  value === undefined || value === null ? '' : typeof value === 'string' ? value : JSON.stringify(value)

export const variantsOf = (filters: FlagFilters | null): Variant[] => filters?.multivariate?.variants ?? []
export const isEnrolled = (filters: FlagFilters | null) => filters?.feature_enrollment === true

export function kindOf(flag: Pick<FeatureFlag, 'filters' | 'is_remote_configuration'>): Kind {
  if (flag.is_remote_configuration) return 'config'
  return variantsOf(flag.filters).length > 0 ? 'variants' : 'boolean'
}

export function toForm(flag: FeatureFlag): FlagForm {
  // What the server cannot read starts from nothing, and is replaced when it is saved.
  const filters = flag.broken ? {} : (flag.filters ?? {})
  const variants = variantsOf(filters)
  const fresh = newForm()
  return {
    key: flag.key,
    name: flag.name,
    tags: flag.tags,
    active: flag.active,
    kind: kindOf({ ...flag, filters }),
    groupType: filters.aggregation_group_type_index ?? null,
    conditions: flag.broken ? fresh.conditions : (filters.groups ?? []),
    variants:
      variants.length > 0
        ? variants.map((variant) => ({ ...variant, payload: payloadText(filters.payloads?.[variant.key]) }))
        : fresh.variants,
    payload: payloadText(filters.payloads?.true),
    encrypted: flag.has_encrypted_payloads,
    enrollment: isEnrolled(filters),
    persist: flag.ensure_experience_continuity,
    runtime: flag.evaluation_runtime,
    bucketing: flag.bucketing_identifier,
  }
}

function toFilters(form: FlagForm): FlagFilters {
  const payloads: Record<string, string> = {}
  if (form.kind === 'variants') {
    for (const { key, payload } of form.variants) if (payload.trim() !== '') payloads[key] = payload
  } else if (form.payload.trim() !== '') payloads.true = form.payload
  return {
    groups: form.conditions,
    multivariate:
      form.kind === 'variants'
        ? { variants: form.variants.map(({ payload: _, ...variant }) => variant) }
        : null,
    payloads,
    aggregation_group_type_index: form.groupType,
    feature_enrollment: form.enrollment ? true : null,
  }
}

const settings = (form: FlagForm): FlagChange => ({
  key: form.key.trim(),
  name: form.name,
  tags: form.tags,
  active: form.active,
  is_remote_configuration: form.kind === 'config',
  has_encrypted_payloads: form.kind === 'config' && form.encrypted,
  ensure_experience_continuity: form.persist,
  evaluation_runtime: form.runtime,
  bucketing_identifier: form.bucketing,
})

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/** All of a new flag. Of a flag that exists, only what is different: others may edit it too. */
export function toChange(form: FlagForm, flag?: FeatureFlag): FlagChange {
  const filters = toFilters(form)
  if (!flag) return { ...settings(form), filters }
  const before = toForm(flag)
  const old = { settings: settings(before) as Record<string, unknown>, filters: toFilters(before) as Record<string, unknown> }
  const pick = (next: object, from: Record<string, unknown>) =>
    Object.fromEntries(Object.entries(next).filter(([name, value]) => !same(value, from[name])))
  const changedFilters = flag.broken ? filters : (pick(filters, old.filters) as FlagFilters)
  return {
    ...(pick(settings(form), old.settings) as FlagChange),
    ...(Object.keys(changedFilters).length > 0 && { filters: changedFilters }),
    version: flag.version,
    original_flag: flag,
  }
}

function isJson(text: string): boolean {
  try {
    JSON.parse(text)
    return true
  } catch {
    return false
  }
}

export interface Problems {
  key?: string
  /** By position. */
  conditions: Record<number, string>
  variants: Record<number, string>
  variantSum?: string
  payload?: string
}

/** What can be seen without the server. It checks all of this again. */
export function findProblems(form: FlagForm): Problems {
  const problems: Problems = { conditions: {}, variants: {} }
  const key = form.key.trim()
  if (key === '') problems.key = 'A flag needs a key.'
  else if (!/^[\w-]+$/.test(key)) problems.key = 'Only letters, numbers, hyphens and underscores.'
  for (const [index, { properties, rollout_percentage: share }] of form.conditions.entries()) {
    if (!properties.every(isComplete)) problems.conditions[index] = 'A filter is not finished.'
    else if (share !== null && !(share >= 0 && share <= 100)) problems.conditions[index] = 'The rollout must be from 0 to 100%.'
  }
  const wrongJson = 'This is not JSON. Text needs quotes: "like this".'
  if (form.kind === 'variants') {
    const keys = form.variants.map((variant) => variant.key.trim())
    for (const [index, { payload }] of form.variants.entries()) {
      const own = keys[index] ?? ''
      if (own === '') problems.variants[index] = 'A variant needs a key.'
      else if (keys.indexOf(own) !== index) problems.variants[index] = 'Another variant has this key.'
      else if (payload.trim() !== '' && !isJson(payload)) problems.variants[index] = wrongJson
    }
    const sum = form.variants.reduce((total, variant) => total + variant.rollout_percentage, 0)
    if (Math.abs(sum - 100) > 0.01) problems.variantSum = `The shares must add up to 100%. They are ${Number(sum.toFixed(2))}% now.`
  } else if (form.payload.trim() !== '' && !isJson(form.payload)) problems.payload = wrongJson
  else if (form.kind === 'config' && form.payload.trim() === '') problems.payload = 'A remote config flag needs a payload.'
  return problems
}

export const hasProblems = ({ conditions, variants, ...rest }: Problems) =>
  Object.keys(conditions).length + Object.keys(variants).length + Object.keys(rest).length > 0

/** Whole numbers that add up to 100. The first ones get what is left. */
export function evenShares(count: number): number[] {
  const base = Math.floor(100 / count)
  return Array.from({ length: count }, (_, index) => base + (index < 100 - base * count ? 1 : 0))
}

export function describeCondition({ properties, rollout_percentage: share, variant }: Condition, who = 'everybody'): string {
  const target = properties.length === 0 ? who : `those where ${properties.map(describeFilter).join(' and ')}`
  const text = share === null || share >= 100 ? target : `${share}% of ${target}`
  return variant ? `${text}, always “${variant}”` : text
}

/** One line for lists. */
export function describeRollout(flag: FeatureFlag): string {
  if (flag.broken) return 'Cannot be read'
  if (flag.filters?.$too_large_to_show) return 'Too large for this list'
  const conditions = flag.filters?.groups ?? []
  const joined = isEnrolled(flag.filters) ? 'those who joined early access' : ''
  if (conditions.length === 0) return joined === '' ? 'Nobody' : `Only ${joined}`
  const open = conditions.find(({ properties }) => properties.length === 0)
  const share = open?.rollout_percentage ?? 100
  const main =
    conditions.length === 1 && open
      ? share === 0
        ? 'Nobody'
        : share >= 100
          ? 'Everybody'
          : `${share}% of everybody`
      : plural(conditions.length, 'condition')
  return joined === '' ? main : main === 'Nobody' ? `Only ${joined}` : `${main} and ${joined}`
}
