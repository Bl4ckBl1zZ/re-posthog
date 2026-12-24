import { isComplete, type PropertyFilter } from '@/components/property-filter'

import type { TriggerGroup, UrlRule } from './api'
import { toRules, type Values } from './settings'

export interface EventTrigger {
  name: string
  properties: PropertyFilter[]
}

/** A group as it is edited, with nothing missing. */
export interface GroupDraft {
  id: string
  name: string
  /** Percent, as it is typed. */
  sample: string
  /** Seconds, as they are typed. */
  minimum: string
  match: 'any' | 'all'
  events: EventTrigger[]
  urls: string[]
  /** The key, or what else PostHog has stored for it. */
  flag: unknown
}

/** SDKs only know these. */
export const OPERATORS = ['exact', 'is_not', 'icontains', 'not_icontains', 'regex', 'not_regex', 'gt', 'lt']

export function flagName(flag: unknown): string | null {
  if (typeof flag === 'string') return flag === '' ? null : flag
  return typeof flag === 'object' && flag !== null && 'key' in flag && typeof flag.key === 'string' ? flag.key : null
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null

function toEvent(value: unknown): EventTrigger[] {
  if (typeof value === 'string') return value === '' ? [] : [{ name: value, properties: [] }]
  if (!isObject(value) || typeof value.name !== 'string') return []
  return [{ name: value.name, properties: Array.isArray(value.properties) ? (value.properties as PropertyFilter[]) : [] }]
}

export const newDraft = (): GroupDraft => ({
  id: crypto.randomUUID(),
  name: '',
  sample: '100',
  minimum: '0',
  match: 'any',
  events: [],
  urls: [],
  flag: null,
})

export function toDraft({ id, name = '', sampleRate = 1, minDurationMs = 0, conditions = {} }: TriggerGroup): GroupDraft {
  return {
    id: id ?? crypto.randomUUID(),
    name,
    sample: String(Math.round(sampleRate * 10_000) / 100),
    minimum: String(minDurationMs / 1000),
    match: conditions.matchType === 'any' ? 'any' : 'all',
    events: (conditions.events ?? []).flatMap(toEvent),
    urls: (conditions.urls ?? []).flatMap(({ url }) => (url ? [url] : [])),
    flag: conditions.flag ?? null,
  }
}

/** Why it cannot be saved. */
export function problemOf({ name, sample, minimum, events }: GroupDraft): string | undefined {
  if (name.trim() === '') return 'The group needs a name'
  const rate = Number(sample)
  if (sample.trim() === '' || Number.isNaN(rate) || rate < 0 || rate > 100) return 'The share must be from 0 to 100 percent'
  const seconds = Number(minimum || 0)
  if (Number.isNaN(seconds) || seconds < 0 || seconds > 30) return 'The shortest session must be from 0 to 30 seconds'
  for (const event of events) {
    if (event.properties.some((filter) => !isComplete(filter))) return `A condition of ${event.name} is not finished`
    if (event.properties.some(({ operator }) => operator !== undefined && !OPERATORS.includes(operator))) {
      return `A condition of ${event.name} compares in a way that SDKs do not know. They know equals, contains, regular expressions, greater and less`
    }
  }
  return undefined
}

/** What else is in the stored group stays. */
export function fromDraft(draft: GroupDraft, before: TriggerGroup = {}): TriggerGroup {
  const { minDurationMs: _, ...rest } = before
  const milliseconds = Math.round(Number(draft.minimum || 0) * 1000)
  const { events: _events, urls: _urls, flag: _flag, ...conditions } = before.conditions ?? {}
  return {
    ...rest,
    id: draft.id,
    name: draft.name.trim(),
    sampleRate: Math.round(Number(draft.sample) * 100) / 10_000,
    ...(milliseconds > 0 && { minDurationMs: milliseconds }),
    conditions: {
      ...conditions,
      matchType: draft.match,
      ...(draft.events.length > 0 && {
        events: draft.events.map(({ name, properties }) => ({
          name,
          ...(properties.length > 0 && {
            properties: properties.map((filter) => ({
              key: filter.key,
              type: filter.type === 'person' ? 'person' : 'event',
              operator: filter.operator ?? 'exact',
              value: filter.value,
            })),
          }),
        })),
      }),
      ...(draft.urls.length > 0 && { urls: toRules(draft.urls) }),
      ...(flagName(draft.flag) !== null && { flag: draft.flag }),
    },
  }
}

/** Takes the place of the last group, as without any the older triggers would count again. */
export const recordAll = (): TriggerGroup => ({
  id: crypto.randomUUID(),
  name: 'Record all sessions',
  sampleRate: 1,
  conditions: { matchType: 'all' },
})

/** Groups that record what the older triggers do. */
export function fromTriggers({ sample, minimum, match, triggerUrls, events, flag }: Values): TriggerGroup[] {
  const rate = Math.round(Number(sample) * 100) / 10_000
  const shortest = Math.round(Number(minimum) * 1000)
  const urls: UrlRule[] = toRules(triggerUrls)
  const conditions = {
    ...(urls.length > 0 && { urls }),
    ...(events.length > 0 && { events: events.map((name) => ({ name })) }),
    ...(flag !== null && { flag: flag.variant ? flag : flag.key }),
  }
  const group = (name: string, sampleRate: number, inner: NonNullable<TriggerGroup['conditions']>): TriggerGroup => ({
    id: crypto.randomUUID(),
    name,
    sampleRate,
    ...(shortest > 0 && { minDurationMs: shortest }),
    conditions: inner,
  })
  // With "one is enough", the share counts beside the triggers and not on top of them.
  if (match === 'any' && Object.keys(conditions).length > 0 && rate < 1) {
    return [group('Migrated trigger conditions', 1, { matchType: 'any', ...conditions }), group('Migrated baseline sampling', rate, { matchType: 'all' })]
  }
  return [group('Migrated trigger conditions', rate, { matchType: match, ...conditions })]
}

export const hasTriggers = ({ sample, triggerUrls, events, flag }: Values) =>
  triggerUrls.length > 0 || events.length > 0 || flag !== null || Number(sample) < 100
