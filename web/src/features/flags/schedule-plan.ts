import { formatDate } from '@/lib/format'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import type { Condition, FeatureFlag, Interval, ScheduledChange } from './api'
import { DAYS, describeCron, nextRun } from './cron'
import { groupOf, variantsOf } from './model'

export const isPaused = (change: ScheduledChange) =>
  !change.is_recurring && (change.recurrence_interval !== null || change.cron_expression !== null)

/** A change that is still to come, or that somebody can let go on. */
export const isWaiting = (change: ScheduledChange) => change.executed_at === null

/** What comes next, and how far the flag reaches after it. */
export interface Occurrence {
  at: Date
  change: ScheduledChange
  active: boolean
  /** Share of all of the audience that conditions without filters reach. */
  rollout: number | null
  /** Of an added condition. */
  added: number | null
  variants: number | null
}

const MOST = 10
const DAY = 86_400_000
const HORIZON = 90 * DAY

/** The same clock time later, or the last day of a month that is too short. */
function later(from: Date, interval: Interval, timeZone: string): Date {
  const local = new Date(`${toLocalInput(from, timeZone)}:00Z`)
  if (interval === 'daily') local.setUTCDate(local.getUTCDate() + 1)
  else if (interval === 'weekly') local.setUTCDate(local.getUTCDate() + 7)
  else {
    const day = local.getUTCDate()
    local.setUTCDate(1)
    local.setUTCMonth(local.getUTCMonth() + (interval === 'monthly' ? 1 : 12))
    const last = new Date(Date.UTC(local.getUTCFullYear(), local.getUTCMonth() + 1, 0)).getUTCDate()
    local.setUTCDate(Math.min(day, last))
  }
  return fromLocalInput(local.toISOString().slice(0, 16), timeZone)
}

function runsOf(change: ScheduledChange, now: Date, timeZone: string): Date[] {
  const { recurrence_interval: interval, cron_expression: cron } = change
  const zone = change.timezone ?? timeZone
  const end = change.end_date === null ? Infinity : Date.parse(change.end_date)
  const following = (from: Date) => (cron !== null ? nextRun(cron, from, zone) : interval !== null ? later(from, interval, zone) : null)
  let run: Date | null = new Date(change.scheduled_at)
  const runs: Date[] = []
  for (let step = 0; step < 1000 && run && runs.length < MOST; step += 1) {
    if (run.getTime() > end || run.getTime() > now.getTime() + HORIZON) break
    if (run > now) runs.push(run)
    run = following(run)
  }
  // One that is further away than the horizon is still what comes next.
  const first = new Date(change.scheduled_at)
  return runs.length === 0 && first > now && first.getTime() <= end ? [first] : runs
}

function reachOfAll(conditions: readonly Condition[], groupType: number | null): number | null {
  const open = conditions.filter((one) => one.properties.length === 0 && groupOf(one, groupType) === groupType)
  return open.length === 0 ? null : Math.max(...open.map(({ rollout_percentage: share }) => share ?? 100))
}
const groupTypeOf = (flag: FeatureFlag) => flag.filters?.aggregation_group_type_index ?? null
export const rolloutOf = (flag: FeatureFlag) => reachOfAll(flag.filters?.groups ?? [], groupTypeOf(flag))

export function upcoming(changes: readonly ScheduledChange[], flag: FeatureFlag, timeZone: string, now = new Date()): Occurrence[] {
  const runs = changes
    .filter((change) => isWaiting(change) && !isPaused(change))
    .flatMap((change) => runsOf(change, now, timeZone).map((at) => ({ at, change })))
    .toSorted((a, b) => a.at.getTime() - b.at.getTime())
  let state = { active: flag.active, rollout: rolloutOf(flag), variants: variantsOf(flag.filters).length || null }
  return runs.slice(0, MOST).map(({ at, change }) => {
    const { payload } = change
    let added: number | null = null
    if (payload.operation === 'update_status') state = { ...state, active: payload.value }
    if (payload.operation === 'update_variants') state = { ...state, variants: payload.value.variants.length }
    if (payload.operation === 'add_release_condition') {
      const { groups } = payload.value
      added = groups.length === 0 ? null : Math.max(...groups.map(({ rollout_percentage: share }) => share ?? 100))
      const reached = reachOfAll(groups, groupTypeOf(flag))
      if (reached !== null) state = { ...state, rollout: Math.max(state.rollout ?? 0, reached) }
    }
    return { at, change, added, ...state }
  })
}

const clock = (value: string, timeZone: string) => toLocalInput(value, timeZone).slice(11)

function ordinal(day: number): string {
  const end = day % 10 === 1 && day !== 11 ? 'st' : day % 10 === 2 && day !== 12 ? 'nd' : day % 10 === 3 && day !== 13 ? 'rd' : 'th'
  return `${day}${end}`
}

/** "Every Monday at 09:00". Undefined for a change that comes once. */
export function describeRepeat(change: ScheduledChange, timeZone: string): string | undefined {
  const { recurrence_interval: interval, cron_expression: cron, scheduled_at: at } = change
  if (cron !== null) return describeCron(cron) ?? cron
  if (interval === null) return undefined
  const local = new Date(`${toLocalInput(at, timeZone)}:00Z`)
  const time = clock(at, timeZone)
  const day = local.getUTCDate()
  switch (interval) {
    case 'daily':
      return `Every day at ${time}`
    case 'weekly':
      return `Every ${DAYS[local.getUTCDay()]} at ${time}`
    case 'monthly':
      return `Monthly on the ${day >= 29 ? 'last day' : ordinal(day)} at ${time}`
    case 'yearly':
      return `Yearly on ${formatDate(at, timeZone).replace(/ \d{4}$/, '')} at ${time}`
  }
}

/** The rollout goes up here, or it could have. */
export const isStepAt = ({ change, rollout }: Occurrence) => change.payload.operation === 'add_release_condition' && rollout !== null
