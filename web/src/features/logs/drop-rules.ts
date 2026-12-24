import { plainText } from '@/lib/plain-text'

import type { AttributeFilter, NewRule, SamplingRule } from './api'
import { describe } from './filter-list'

/** Rules that leave out logs before they are stored, in PostHog's formats. */

export const DROP_LEVELS = [
  { value: 'DEBUG', label: 'Debug and trace' },
  { value: 'INFO', label: 'Info' },
  { value: 'WARN', label: 'Warn' },
  { value: 'ERROR', label: 'Error and fatal' },
] as const
export type DropLevel = (typeof DROP_LEVELS)[number]['value']
export type Unit = 'logs' | 'kb'

export interface RuleDraft {
  name: string
  enabled: boolean
  action: 'drop' | 'limit' | 'levels'
  service: string
  filters: AttributeFilter[]
  limit: string
  unit: Unit
  /** Percent that is kept of each level. */
  keep: Record<DropLevel, string>
}

export const NEW_RULE: RuleDraft = {
  name: '',
  enabled: true,
  action: 'drop',
  service: '',
  filters: [],
  limit: '100',
  unit: 'logs',
  keep: { DEBUG: '100', INFO: '100', WARN: '100', ERROR: '100' },
}

type Raw = Record<string, unknown>
const isObject = (value: unknown): value is Raw => typeof value === 'object' && value !== null && !Array.isArray(value)

/** Null if one of several is enough, or if it has parts that the form does not. */
function flat(group: unknown): AttributeFilter[] | null {
  if (group === undefined || group === null) return []
  if (!isObject(group)) return null
  if (Array.isArray(group.values)) {
    if (group.type === 'OR' && group.values.length > 1) return null
    const parts = group.values.map(flat)
    return parts.includes(null) ? null : parts.flatMap((part) => part ?? [])
  }
  const { key, type, operator, value } = group
  if (typeof key !== 'string' || typeof type !== 'string') return null
  const values = (Array.isArray(value) ? value : [value]).filter((one) => one !== undefined && one !== null).map(String)
  return [
    {
      key,
      type: type as AttributeFilter['type'],
      operator: typeof operator === 'string' ? operator : 'exact',
      ...(values.length > 0 && { value: values }),
    },
  ]
}

const LEVELS = DROP_LEVELS.map(({ value }) => value)

/** The rule as the form shows it. Null if it can do more than the form, which would lose that. */
export function toRuleDraft({ name, enabled, rule_type, scope_service, scope_path_pattern, config }: SamplingRule): RuleDraft | null {
  const filters = flat(config.filter_group)
  const isMore = ['patterns', 'match_attribute_key', 'always_keep', 'burst_logs', 'burst_kb'].some(
    (key) => config[key] !== undefined && config[key] !== null && !(Array.isArray(config[key]) && config[key].length === 0),
  )
  if (filters === null || isMore || scope_path_pattern) return null
  const shared = { ...NEW_RULE, name, enabled, service: scope_service ?? '', filters }
  if (rule_type === 'path_drop') return { ...shared, action: 'drop' }
  if (rule_type === 'rate_limit') {
    const isSize = typeof config.kb_per_second === 'number'
    return { ...shared, action: 'limit', unit: isSize ? 'kb' : 'logs', limit: plainText(isSize ? config.kb_per_second : config.logs_per_second) }
  }
  const actions = isObject(config.actions) ? config.actions : {}
  const keep = { ...NEW_RULE.keep }
  for (const level of LEVELS) {
    const action = actions[level]
    if (!isObject(action)) continue
    if (action.type === 'drop') keep[level] = '0'
    if (action.type === 'sample') keep[level] = String(Math.round((typeof action.rate === 'number' ? action.rate : 1) * 1000) / 10)
  }
  return { ...shared, action: 'levels', keep }
}

const group = (filters: AttributeFilter[]) => ({ filter_group: { type: 'AND', values: [{ type: 'AND', values: filters }] } })

export function toRule({ name, enabled, action, service, filters, limit, unit, keep }: RuleDraft): NewRule {
  const shared = { name: name.trim(), enabled, scope_service: service.trim() || null }
  if (action === 'drop') return { ...shared, rule_type: 'path_drop', config: group(filters) }
  if (action === 'limit') {
    const amount = { [unit === 'kb' ? 'kb_per_second' : 'logs_per_second']: Number(limit) }
    return { ...shared, rule_type: 'rate_limit', config: { ...amount, ...(filters.length > 0 && group(filters)) } }
  }
  const actions = Object.fromEntries(
    LEVELS.map((level) => {
      const rate = Number(keep[level]) / 100
      return [level, rate >= 1 ? { type: 'keep' } : rate <= 0 ? { type: 'drop' } : { type: 'sample', rate }]
    }),
  )
  return { ...shared, rule_type: 'severity_sampling', config: { actions } }
}

/** What is missing before it can be saved, or null. */
export function ruleProblem({ name, action, filters, limit, keep }: RuleDraft): string | null {
  if (name.trim() === '') return 'Give the rule a name.'
  if (action === 'drop' && filters.length === 0) return 'Add a filter: a rule without any would drop everything.'
  const amount = Number(limit)
  if (action === 'limit' && !(Number.isInteger(amount) && amount >= 1 && amount <= 1e6)) return 'The limit must be from 1 to 1,000,000.'
  const isShare = (value: string) => value.trim() !== '' && Number(value) >= 0 && Number(value) <= 100
  if (action === 'levels' && !LEVELS.every((level) => isShare(keep[level]))) return 'Keep 0 to 100 percent of each level.'
  return null
}

export const typeOf = ({ rule_type }: Pick<SamplingRule, 'rule_type'>) =>
  ({ path_drop: 'Drop', rate_limit: 'Rate limit', severity_sampling: 'Sample by level' })[rule_type]

/** What the rule does, in one line. */
export function describeRule(rule: SamplingRule): string {
  const things = rule.source === 'spans' ? 'spans' : 'logs'
  const from = rule.scope_service === null ? '' : ` of ${rule.scope_service}`
  const { kb_per_second: size, logs_per_second: count } = rule.config
  if (rule.rule_type === 'rate_limit') {
    const limit = typeof size === 'number' ? `${size} KB` : `${typeof count === 'number' ? count : '?'} ${things}`
    return `At most ${limit} per second${from}`
  }
  if (rule.rule_type === 'path_drop') {
    const filters = flat(rule.config.filter_group) ?? []
    return `${filters.length === 0 ? `Matching ${things}` : filters.map(describe).join(' and ')}${from}`
  }
  const draft = toRuleDraft(rule)
  const parts = draft ? DROP_LEVELS.filter(({ value }) => draft.keep[value] !== '100').map(({ value, label }) => `${label} ${draft.keep[value]}%`) : []
  return `Keeps ${parts.length === 0 ? 'everything' : parts.join(', ')}${from}`
}
