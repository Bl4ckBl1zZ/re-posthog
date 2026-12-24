import { describeFilter, isComplete } from '@/components/property-filter'

import type { Bucketing, Condition, FeatureFlag, FlagChange, FlagFilters, Runtime, Variant } from './api'

export type Kind = 'boolean' | 'variants' | 'config'

/** What the form edits. Payloads are texts, because half-typed JSON must stay. */
export interface FlagForm {
  key: string
  name: string
  tags: string[]
  active: boolean
  kind: Kind
  /** Index of the kind of group for conditions that name none. `null` is persons. */
  groupType: number | null
  /** The first condition that fits decides. */
  earlyExit: boolean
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
  earlyExit: false,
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
    earlyExit: filters.early_exit === true,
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
    // The same for everybody.
    groups: form.kind === 'config' ? [everybody()] : form.conditions,
    multivariate:
      form.kind === 'variants'
        ? { variants: form.variants.map(({ payload: _, ...variant }) => variant) }
        : null,
    payloads,
    aggregation_group_type_index: form.kind === 'config' ? null : form.groupType,
    feature_enrollment: form.enrollment ? true : null,
    early_exit: form.earlyExit ? true : null,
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

export function isJson(text: string): boolean {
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
  // Remote config is the same for everybody, so what was there before does not matter.
  for (const [index, condition] of (form.kind === 'config' ? [] : form.conditions).entries()) {
    const { properties, rollout_percentage: share } = condition
    const group = groupOf(condition, form.groupType)
    if (!properties.every(isComplete)) problems.conditions[index] = 'A filter is not finished.'
    else if (properties.some((one) => one.type === 'group' && one.group_type_index !== group)) {
      problems.conditions[index] = 'A filter is about another kind of group than the one that this set targets.'
    } else if (share !== null && !(share >= 0 && share <= 100)) problems.conditions[index] = 'The rollout must be from 0 to 100%.'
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
    // Not a number while a field is empty.
    if (Number.isNaN(sum)) problems.variantSum = 'Every variant needs a share.'
    else if (Math.abs(sum - 100) > 0.01) problems.variantSum = `The shares must add up to 100%. They are ${Number(sum.toFixed(2))}% now.`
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

/** For whom a condition is. Its own kind of group comes before that of the flag. */
export const groupOf = (condition: Condition, groupType: number | null): number | null =>
  condition.aggregation_group_type_index === undefined ? groupType : condition.aggregation_group_type_index

export function describeCondition({ properties, rollout_percentage: share, variant }: Condition, who = 'everybody'): string {
  const target = properties.length === 0 ? who : `those where ${properties.map(describeFilter).join(' and ')}`
  const text = share === null || share >= 100 ? target : `${share}% of ${target}`
  return variant ? `${text}, always “${variant}”` : text
}

/** What a closed condition set shows. */
export function summarizeCondition({ description, properties }: Condition, audience: string): string {
  if (description) return description
  if (properties.length === 0) return `All ${audience}`
  const [first] = properties
  if (properties.length === 1 && first) return describeFilter(first)
  return `${properties.length} filters: ${properties.map(describeFilter).join(' and ')}`
}

const isOpen = ({ properties, rollout_percentage: share }: Condition) => properties.length === 0 && (share ?? 100) >= 100

/** Positions of conditions that nobody reaches, as one before them already takes everybody. */
export function unreachable(conditions: readonly Condition[], groupType: number | null): Set<number> {
  const found = new Set<number>()
  const taken = new Set<number | null>()
  for (const [index, condition] of conditions.entries()) {
    const group = groupOf(condition, groupType)
    if (taken.has(group)) found.add(index)
    if (isOpen(condition)) taken.add(group)
  }
  return found
}

type Released = Pick<FlagForm, 'active' | 'kind' | 'conditions'>
/** Does everybody get it? */
export const reachesAll = ({ active, kind, conditions }: Released) => active && kind !== 'config' && conditions.some(isOpen)

/** What a save would change, for the question before it. */
export function describeChanges(before: FlagForm, after: FlagForm): string[] {
  const changes: string[] = []
  if (before.active !== after.active) changes.push(after.active ? 'Enable the feature flag' : 'Disable the feature flag')
  if (before.key !== after.key) changes.push(`Change the key from “${before.key}” to “${after.key}”`)
  if (before.kind !== after.kind) changes.push('Change the type of the flag')
  if (after.kind !== 'config') {
    const pairs = after.conditions.map((condition, index) => [before.conditions[index], condition] as const)
    const shares = pairs.filter(([old, next]) => old && old.rollout_percentage !== next.rollout_percentage)
    for (const [old, next] of shares) {
      const index = after.conditions.indexOf(next) + 1
      changes.push(`Rollout of condition set ${index} from ${old?.rollout_percentage ?? 100}% to ${next.rollout_percentage ?? 100}%`)
    }
    if (after.conditions.length > before.conditions.length) changes.push('Condition sets added')
    if (after.conditions.length < before.conditions.length) changes.push('Condition sets removed')
    const rest = ({ rollout_percentage: _, description: __, ...condition }: Condition) => condition
    if (pairs.some(([old, next]) => old && !same(rest(old), rest(next)))) changes.push('Release conditions changed')
    if (before.earlyExit !== after.earlyExit) {
      changes.push(after.earlyExit ? 'Stop at the first condition set that matches' : 'Look at all condition sets')
    }
  }
  if (after.kind === 'variants' && before.kind === 'variants') {
    const plain = (form: FlagForm) => form.variants.map(({ payload: _, ...variant }) => variant)
    if (after.variants.length > before.variants.length) changes.push('Variants added')
    else if (after.variants.length < before.variants.length) changes.push('Variants removed')
    else if (!same(plain(before), plain(after))) changes.push('Variants changed')
  }
  const payloads = (form: FlagForm) => (form.kind === 'variants' ? form.variants.map(({ payload }) => payload) : [form.payload])
  if (before.kind === after.kind && !same(payloads(before), payloads(after))) changes.push('Payloads changed')
  if (before.bucketing !== after.bucketing) changes.push('How shares are chosen')
  if (before.persist !== after.persist) changes.push(after.persist ? 'Keep the result at sign-in' : 'Do not keep the result at sign-in')
  if (before.runtime !== after.runtime) changes.push('Where the flag is evaluated')
  return changes
}

/** One line for lists, as in "50% of all users". */
export function describeRollout(flag: Pick<FeatureFlag, 'filters'> & { broken?: boolean }, audienceOf = (_: number | null) => 'users'): string {
  if (flag.broken) return 'Cannot be read'
  const filters = flag.filters
  if (filters?.$too_large_to_show) return 'Too large for this list'
  const conditions = filters?.groups ?? []
  const joined = isEnrolled(filters) ? 'early access' : ''
  const [first] = conditions
  const isEmpty = conditions.every(({ rollout_percentage: share }) => share === 0)
  let main = 'Multiple groups'
  const open = conditions.find(isOpen)
  const audience = (condition: Condition) => audienceOf(groupOf(condition, filters?.aggregation_group_type_index ?? null))
  if (!first || isEmpty) main = joined === '' ? `No ${audienceOf(filters?.aggregation_group_type_index ?? null)}` : ''
  else if (open) main = `100% of all ${audience(open)}`
  else if (conditions.length === 1) {
    main = `${first.rollout_percentage ?? 100}% of ${first.properties.length === 0 ? `all ${audience(first)}` : 'one group'}`
  }
  if (joined === '') return main
  return main === '' ? `Only ${joined}` : `${main} and ${joined}`
}

export interface Template {
  id: string
  name: string
  description: string
  apply: (form: FlagForm, about: { email: string }) => FlagForm
}

const shares = (form: FlagForm): FlagForm['variants'] => form.variants.map((variant) => ({ ...variant, rollout_percentage: 50 }))
const ofDomain = (email: string): Condition => ({
  properties: [{ type: 'person', key: 'email', operator: 'icontains', value: email.includes('@') ? email.slice(email.indexOf('@')) : '@example.com' }],
  rollout_percentage: 0,
  variant: null,
})

/** Starts of a new flag. Nothing is released before somebody moves the share. */
export const TEMPLATES: Template[] = [
  {
    id: 'simple',
    name: 'Percentage rollout',
    description: 'Roll out a new feature to a percentage of users. Start small, then increase over time.',
    apply: (form) => ({ ...form, key: 'my-feature', kind: 'boolean' }),
  },
  {
    id: 'targeted',
    name: 'Targeted release',
    description: 'Release to specific users by their properties, such as their email domain.',
    apply: (form, { email }) => ({ ...form, key: 'targeted-release', kind: 'boolean', conditions: [ofDomain(email)] }),
  },
  {
    id: 'multivariate',
    name: 'Multivariate',
    description: 'Several versions of a feature, each for a share of the users.',
    apply: (form) => ({ ...form, key: 'multivariate-flag', kind: 'variants', variants: shares(form) }),
  },
  {
    id: 'targeted-multivariate',
    name: 'Targeted multivariate',
    description: 'Several versions, only for users that fit your conditions.',
    apply: (form, { email }) => ({
      ...form,
      key: 'targeted-multivariate',
      kind: 'variants',
      variants: shares(form),
      conditions: [ofDomain(email)],
    }),
  },
  {
    id: 'remote-config',
    name: 'Remote config',
    description: 'Change values of your app without a release. The payload is the same for everybody.',
    apply: (form) => ({ ...form, kind: 'config' }),
  },
]

/** What the project wants new flags to start with. The names are those of PostHog. */
export interface FlagDefaults {
  persist: boolean
  confirm: boolean
  message: string
  conditions: Condition[] | undefined
}
export function toDefaults(settings: Record<string, unknown>): FlagDefaults {
  const stored = settings.default_release_conditions as { enabled?: boolean; default_groups?: Condition[] } | null | undefined
  const groups = Array.isArray(stored?.default_groups) ? stored.default_groups : []
  return {
    persist: settings.flags_persistence_default === true,
    confirm: settings.feature_flag_confirmation_enabled === true,
    message: typeof settings.feature_flag_confirmation_message === 'string' ? settings.feature_flag_confirmation_message : '',
    conditions: stored?.enabled === true && groups.length > 0 ? groups : undefined,
  }
}
export const startForm = (defaults: FlagDefaults): FlagForm => ({
  ...newForm(),
  persist: defaults.persist,
  ...(defaults.conditions && { conditions: defaults.conditions }),
})
