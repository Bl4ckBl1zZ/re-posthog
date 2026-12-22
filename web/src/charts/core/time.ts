import type { Interval } from '../types'
import { DEFAULT_LOCALE } from './format'

/** Wall clock in the project's time zone. */
export interface Wall {
  year: number
  /** 1 to 12. */
  month: number
  day: number
  hour: number
  minute: number
  second: number
}

const zones = new Map<string, Intl.DateTimeFormat>()

function zone(timezone: string): Intl.DateTimeFormat {
  let format = zones.get(timezone)
  if (!format) {
    const options: Intl.DateTimeFormatOptions = {
      year: 'numeric',
      month: 'numeric',
      day: 'numeric',
      hour: 'numeric',
      minute: 'numeric',
      second: 'numeric',
      hourCycle: 'h23',
    }
    try {
      format = new Intl.DateTimeFormat('en-US', { ...options, timeZone: timezone })
    } catch {
      // A zone this browser does not know. UTC keeps the chart readable.
      format = new Intl.DateTimeFormat('en-US', { ...options, timeZone: 'UTC' })
    }
    zones.set(timezone, format)
  }
  return format
}

export function wallClock(instant: number, timezone: string): Wall {
  const wall: Record<string, number> = {}
  for (const { type, value } of zone(timezone).formatToParts(instant)) wall[type] = Number(value)
  return wall as unknown as Wall
}

/** Milliseconds as if the wall clock were UTC. Only for arithmetic and labels. */
export function wallMs({ year, month, day, hour, minute, second }: Wall): number {
  return Date.UTC(year, month - 1, day, hour, minute, second)
}

function fromMs(ms: number): Wall {
  const date = new Date(ms)
  return {
    year: date.getUTCFullYear(),
    month: date.getUTCMonth() + 1,
    day: date.getUTCDate(),
    hour: date.getUTCHours(),
    minute: date.getUTCMinutes(),
    second: date.getUTCSeconds(),
  }
}

const DAY = 86400_000

/**
 * The instant at which the zone's clock shows this time. A repeated hour has two;
 * `later` picks the second. A skipped time moves forward by the size of the gap.
 */
export function toInstant(wall: Wall, timezone: string, later = false): number {
  const shown = wallMs(wall)
  const offset = (instant: number) => wallMs(wallClock(instant, timezone)) - instant
  const before = shown - offset(shown - DAY)
  const after = shown - offset(shown + DAY)
  const valid = [before, after].filter((instant) => instant + offset(instant) === shown)
  if (!valid.length) return before
  return later ? Math.max(...valid) : Math.min(...valid)
}

export interface Bucket {
  wall: Wall
  /** Second pass through an hour the clock repeats. */
  repeated: boolean
}

const DATE = /^(\d{4})-(\d\d)-(\d\d)(?:[ T](\d\d):(\d\d)(?::(\d\d)(?:\.\d+)?)?)?$/

/** Reads the `days` of a result. See TrendResult for the formats. */
export function parseBuckets(days: readonly string[], timezone: string): Bucket[] {
  let previous = NaN
  return days.map((text) => {
    const match = DATE.exec(text)
    let wall: Wall
    if (match) {
      const [year, month, day, hour, minute, second] = match.slice(1).map((part) => Number(part ?? 0))
      wall = { year: year!, month: month!, day: day!, hour: hour!, minute: minute!, second: second! }
    } else {
      const instant = Date.parse(text)
      wall = Number.isNaN(instant) ? fromMs(0) : wallClock(instant, timezone)
    }
    const shown = wallMs(wall)
    // Clocks only show a time again, or an earlier one, after going back.
    const repeated = shown <= previous
    previous = Math.max(shown, Number.isNaN(previous) ? shown : previous)
    return { wall, repeated }
  })
}

export function bucketStart({ wall, repeated }: Bucket, timezone: string): number {
  return toInstant(wall, timezone, repeated)
}

/** End of a period, or of the last of `count`. A day can last 23 or 25 hours, so whole days are counted on the wall clock. */
export function bucketEnd(bucket: Bucket, interval: Interval, timezone: string, count = 1): number {
  const { wall } = bucket
  switch (interval) {
    case 'second':
      return bucketStart(bucket, timezone) + count * 1000
    case 'minute':
      return bucketStart(bucket, timezone) + count * 60_000
    case 'hour':
      return bucketStart(bucket, timezone) + count * 3600_000
    case 'day':
    case 'week':
      return toInstant(fromMs(wallMs(wall) + count * (interval === 'day' ? 1 : 7) * DAY), timezone)
    default: {
      const months = interval === 'month' ? 1 : interval === 'quarter' ? 3 : 12
      return toInstant(fromMs(Date.UTC(wall.year, wall.month - 1 + count * months, 1)), timezone)
    }
  }
}

/** Index of the first period that had not ended at `computedAt`; the length when all had. */
export function incompleteFrom(
  buckets: readonly Bucket[],
  interval: Interval,
  timezone: string,
  computedAt: number,
): number {
  let index = buckets.length
  while (index > 0 && bucketEnd(buckets[index - 1]!, interval, timezone) > computedAt) index--
  return index
}

/** The period an annotation belongs to, or -1 when it is outside the range. */
export function bucketOf(date: string, buckets: readonly Bucket[], interval: Interval, timezone: string): number {
  const last = buckets[buckets.length - 1]
  if (!last) return -1
  const instant = bucketStart(parseBuckets([date], timezone)[0]!, timezone)
  if (instant >= bucketEnd(last, interval, timezone)) return -1
  let low = 0
  let high = buckets.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (bucketStart(buckets[middle]!, timezone) <= instant) low = middle + 1
    else high = middle
  }
  return low - 1
}

const labels = new Map<string, Intl.DateTimeFormat>()

function label(ms: number, locale: string, options: Intl.DateTimeFormatOptions): string {
  const key = locale + JSON.stringify(options)
  let format = labels.get(key)
  if (!format) labels.set(key, (format = new Intl.DateTimeFormat(locale, { ...options, timeZone: 'UTC' })))
  return format.format(ms)
}

const LONG: Intl.DateTimeFormatOptions = { year: 'numeric', month: 'short', day: 'numeric' }

/** Days since the week began. */
function dayOfWeek(wall: Wall, weekStart: 0 | 1): number {
  return (new Date(wallMs(wall)).getUTCDay() - weekStart + 7) % 7
}

function isSubDay(interval: Interval): boolean {
  return interval === 'second' || interval === 'minute' || interval === 'hour'
}

/**
 * Full name of a period, for tooltips and tables. A week starts on its own date;
 * `weekStart` is for results that date it by another day.
 */
export function bucketTitle(
  bucket: Bucket,
  interval: Interval,
  timezone: string,
  weekStart?: 0 | 1,
  locale = DEFAULT_LOCALE,
): string {
  const ms = wallMs(bucket.wall)
  switch (interval) {
    case 'week': {
      const start = weekStart === undefined ? ms : ms - dayOfWeek(bucket.wall, weekStart) * DAY
      return `${label(start, locale, LONG)} – ${label(start + 6 * DAY, locale, LONG)}`
    }
    case 'month':
      return label(ms, locale, { year: 'numeric', month: 'long' })
    case 'quarter':
      return `Q${Math.ceil(bucket.wall.month / 3)} ${bucket.wall.year}`
    case 'year':
      return String(bucket.wall.year)
    case 'day':
      return label(ms, locale, { ...LONG, weekday: 'short' })
    default: {
      const text = label(ms, locale, {
        ...LONG,
        weekday: 'short',
        hour: 'numeric',
        minute: '2-digit',
        ...(interval === 'second' ? { second: '2-digit' } : {}),
      })
      // The hour the clock repeats needs its zone to be told apart.
      const first = toInstant(bucket.wall, timezone)
      if (first === toInstant(bucket.wall, timezone, true)) return text
      const name = new Intl.DateTimeFormat(locale, { timeZone: timezone, timeZoneName: 'short' })
        .formatToParts(bucketStart(bucket, timezone))
        .find((part) => part.type === 'timeZoneName')
      return `${text} ${name?.value ?? ''}`
    }
  }
}

export interface Tick {
  index: number
  label: string
}

type Test = (wall: Wall, before: Wall | undefined) => boolean

const every: Test = () => true
const sameDay = (a: Wall, b: Wall) => a.day === b.day && a.month === b.month && a.year === b.year
/** Compares with the period before, because midnight or the 1st may be missing. */
const startsDay: Test = (wall, before) => (before ? !sameDay(wall, before) : wall.hour + wall.minute === 0)
const startsMonth: Test = (wall, before) => (before ? before.month !== wall.month : wall.day === 1)
const startsYears =
  (count: number): Test =>
  (wall, before) =>
    wall.year % count === 0 && (before ? before.year !== wall.year : wall.month === 1)

function levels(interval: Interval, weekStart: 0 | 1): Test[] {
  const on =
    (part: 'second' | 'minute' | 'hour', step: number): Test =>
    (wall) =>
      wall[part] % step === 0 &&
      (part === 'second' || wall.second === 0) &&
      (part !== 'hour' || wall.minute === 0)
  const tests: Test[] = [every]
  if (interval === 'second') tests.push(on('second', 5), on('second', 15), on('second', 30), on('minute', 1))
  if (interval === 'second' || interval === 'minute') {
    tests.push(on('minute', 5), on('minute', 15), on('minute', 30), on('hour', 1))
  }
  if (isSubDay(interval)) tests.push(on('hour', 3), on('hour', 6), on('hour', 12), startsDay)
  if (isSubDay(interval) || interval === 'day') {
    tests.push((wall, before) => startsDay(wall, before) && dayOfWeek(wall, weekStart) === 0)
  }
  if (interval !== 'year') {
    tests.push(startsMonth, (wall, before) => startsMonth(wall, before) && wall.month % 3 === 1, startsYears(1))
  }
  tests.push(startsYears(2), startsYears(5), startsYears(10))
  return tests
}

function tickLabel(wall: Wall, before: Wall | undefined, interval: Interval, coarse: boolean, locale: string): string {
  const ms = wallMs(wall)
  if (interval === 'year') return String(wall.year)
  if (interval === 'quarter') return `Q${Math.ceil(wall.month / 3)} ${wall.year}`
  if (coarse || interval === 'month') {
    return label(ms, locale, wall.month === 1 || !before ? { month: 'short', year: 'numeric' } : { month: 'short' })
  }
  if (isSubDay(interval) && !startsDay(wall, before)) {
    return label(ms, locale, {
      hour: 'numeric',
      minute: '2-digit',
      ...(interval === 'second' ? { second: '2-digit' } : {}),
    })
  }
  return label(ms, locale, { month: 'short', day: 'numeric' })
}

const GAP = 14

/** The finest natural steps (hours, days, weeks, months) whose labels fit side by side. */
export function timeTicks(
  buckets: readonly Bucket[],
  interval: Interval,
  x: (index: number) => number,
  measure: (text: string) => number,
  weekStart: 0 | 1 = 0,
  locale = DEFAULT_LOCALE,
): Tick[] {
  const fits = (ticks: Tick[]) =>
    ticks.every(({ index, label }, i) => {
      const next = ticks[i + 1]
      return !next || x(next.index) - x(index) >= (measure(label) + measure(next.label)) / 2 + GAP
    })
  const tests = levels(interval, weekStart)
  const month = tests.indexOf(startsMonth)
  for (const [level, test] of tests.entries()) {
    const ticks: Tick[] = []
    buckets.forEach(({ wall }, index) => {
      const before = buckets[index - 1]?.wall
      if (!test(wall, before)) return
      const first = ticks.length === 0 ? undefined : before
      const coarse = month >= 0 && level >= month
      ticks.push({ index, label: tickLabel(wall, coarse ? first : before, interval, coarse, locale) })
    })
    if (ticks.length < Math.min(3, buckets.length)) break
    if (fits(ticks)) return ticks
  }
  // Natural steps would leave one or two labels, or none that fit.
  for (let step = 1; step < buckets.length; step++) {
    const ticks: Tick[] = []
    for (let index = 0; index < buckets.length; index += step) {
      ticks.push({
        index,
        label: tickLabel(buckets[index]!.wall, buckets[index - 1]?.wall, interval, false, locale),
      })
    }
    if (fits(ticks)) return ticks
  }
  const only = buckets[0]
  return only ? [{ index: 0, label: tickLabel(only.wall, undefined, interval, false, locale) }] : []
}
