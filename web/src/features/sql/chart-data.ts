import { type Interval, type TrendResult, writeDate } from '@/charts'
import { parseBuckets } from '@/charts/core/time'

import { type ChartLook, colorLook, type ColumnSettings, record, type SeriesKind, seriesLook, type ValueLook, valueKey } from './looks'
import type { ChartSettings } from './node'

/** Rows of a query with their columns. */
export interface Rows {
  columns: readonly string[]
  /** ClickHouse types, in the order of the columns. */
  types: readonly string[]
  rows: readonly (readonly unknown[])[]
}

const inner = (type: string) => type.replace(/^LowCardinality\((.*)\)$/, '$1').replace(/^Nullable\((.*)\)$/, '$1')
export const isNumeric = (type = '') => /^(U?Int|Float|Decimal)/.test(inner(type))
export const isTime = (type = '') => /^Date/.test(inner(type))

/** The types by the values, for results that came without. */
export const typesOf = (columns: readonly string[], rows: Rows['rows']) =>
  columns.map((_, at) => {
    const values = rows.map((row) => row[at]).filter((value) => value !== null && value !== undefined)
    if (values.length === 0) return 'String'
    if (values.every((value) => typeof value === 'number')) return 'Float64'
    return values.every((value) => typeof value === 'string' && /^\d{4}-\d\d-\d\d([T ]|$)/.test(value)) ? 'DateTime' : 'String'
  })

/** The columns that a chart shows. */
export interface Choice {
  x: string | null
  y: string[]
  breakdown: string | null
}

/** Those that were picked, as far as they still exist, or fitting ones. */
export function choose({ columns, types, rows }: Rows, settings: ChartSettings): Choice {
  const has = (name: string | null | undefined): name is string => typeof name === 'string' && columns.includes(name)
  const typeOf = (name: string) => types[columns.indexOf(name)]
  const x = has(settings.x)
    ? settings.x
    : (columns.find((name) => isTime(typeOf(name))) ?? columns.find((name) => !isNumeric(typeOf(name))) ?? null)
  const picked = settings.y?.filter(has) ?? []
  const y = picked.length > 0 ? picked : columns.filter((name) => name !== x && isNumeric(typeOf(name)))
  const rest = columns.filter((name) => name !== x && !y.includes(name))
  let breakdown: string | null = null
  if (has(settings.breakdown)) breakdown = rest.includes(settings.breakdown) ? settings.breakdown : null
  else if (settings.breakdown !== null && x !== null && isTime(typeOf(x))) {
    // Several rows for the same time: another column tells them apart.
    const at = columns.indexOf(x)
    if (new Set(rows.map((row) => row[at])).size < rows.length) breakdown = rest[0] ?? null
  }
  return { x, y, breakdown }
}

export const toNumber = (value: unknown): number | null => {
  if (value === null || value === undefined || value === '') return null
  const number = Number(value)
  return Number.isFinite(number) ? number : null
}

export const toLabel = (value: unknown): string =>
  value === null || value === undefined ? '(empty)' : typeof value === 'string' ? value : JSON.stringify(value)

const STEPS: [Interval, seconds: number][] = [
  ['year', 360 * 86_400],
  ['quarter', 85 * 86_400],
  ['month', 27 * 86_400],
  ['week', 7 * 86_400 - 3600],
  // A day in which the clock changes has 23 hours.
  ['day', 23 * 3600],
  ['hour', 3600],
  ['minute', 60],
]

/** The distance of neighbours, as the largest unit that fits into all of them. */
export function intervalOf(times: readonly string[]): Interval {
  const sorted = times.map((time) => Date.parse(time) / 1000).filter(Number.isFinite).sort((a, b) => a - b)
  let least = Infinity
  for (const [index, time] of sorted.entries()) {
    const step = time - (sorted[index - 1] ?? -Infinity)
    if (step > 0) least = Math.min(least, step)
  }
  if (least === Infinity) return times.some((time) => !/^\d{4}-\d\d-\d\d(T00:00:00.*)?$/.test(time)) ? 'hour' : 'day'
  return STEPS.find(([, seconds]) => least >= seconds)?.[0] ?? 'second'
}

/** More lines or bars than this cannot be told apart. */
const MAX_SERIES = 50
const MAX_BARS = 100

export interface ChartData {
  results: TrendResult[]
  interval: Interval
  /** What the chart does not show, in words. */
  notes: string[]
}

/** How the values are drawn: what an insight stores about the chart and about its columns. */
export interface Looks {
  look: ChartLook
  columns: Record<string, ColumnSettings | undefined>
  /** Of columns that do not say it. */
  kind: SeriesKind
}

const PLAIN: Looks = { look: {}, columns: {}, kind: 'line' }

/**
 * One series for each Y column and value of the breakdown. Rows for the same place are added up, as in
 * PostHog. `placeOf` finds the place of a row, if it has one.
 */
function series({ columns, rows }: Rows, { y, breakdown }: Choice, { look, columns: settings, kind }: Looks, days: string[], placeOf: (row: readonly unknown[]) => number | undefined) {
  const splitAt = breakdown === null ? -1 : columns.indexOf(breakdown)
  const chosen = record<Record<string, ValueLook>>(look.resultCustomizations)
  const found = new Map<string, TrendResult>()
  let isRepeated = false
  let left = 0
  for (const [order, name] of y.entries()) {
    const valueAt = columns.indexOf(name)
    const own = record<{ label?: string }>(settings[name]?.display).label || name
    const prefix = y.length > 1 ? `${own} - ` : ''
    const seen = new Set<string>()
    for (const row of rows) {
      const index = placeOf(row)
      if (index === undefined) continue
      const value = splitAt < 0 ? null : toLabel(row[splitAt])
      const key = JSON.stringify([order, value])
      let one = found.get(key)
      if (!one) {
        if (found.size >= MAX_SERIES) {
          left++
          continue
        }
        one = {
          label: value === null ? name : `${prefix}${value}`,
          order,
          breakdown_value: value,
          days,
          data: days.map(() => null),
          count: 0,
          look: seriesLook(settings[name], kind, value === null ? undefined : { look: chosen[valueKey(row[splitAt])], prefix }),
        }
        found.set(key, one)
      }
      const place = `${key} ${index}`
      if (seen.has(place)) isRepeated = true
      seen.add(place)
      const number = toNumber(row[valueAt])
      if (number !== null) one.data[index] = (one.data[index] ?? 0) + number
    }
  }
  const results = [...found.values()]
  for (const one of results) {
    if (look.showNullsAsZero === true) one.data = one.data.map((value) => value ?? 0)
    one.count = one.data.reduce<number>((sum, value) => sum + (value ?? 0), 0)
  }
  const notes = []
  if (left > 0) notes.push(`Only the first ${MAX_SERIES} series are shown.`)
  return { results, notes, isRepeated }
}

/** The values over time. */
export function overTime(data: Rows, choice: Choice, looks: Looks = PLAIN): ChartData {
  const { columns, rows } = data
  const xAt = choice.x === null ? -1 : columns.indexOf(choice.x)
  const times = [...new Set(rows.map((row) => row[xAt]).filter((time) => typeof time === 'string'))]
  times.sort((a, b) => Date.parse(a) - Date.parse(b))
  const interval = intervalOf(times)
  const hasDays = !['hour', 'minute', 'second'].includes(interval)
  const days = times.map((time) => (hasDays ? time.slice(0, 10) : time))
  const place = new Map(times.map((time, index) => [time, index]))
  const { results, notes, isRepeated } = series(data, choice, looks, days, (row) => place.get(row[xAt] as string))
  if (isRepeated) notes.push('Some times have several rows, which are added up. Pick a column to split by.')
  return { results, interval, notes }
}

/** The values for each of some names, side by side. */
export function byName(data: Rows, choice: Choice, looks: Looks = PLAIN): Omit<ChartData, 'interval'> & { labels: string[] } {
  const xAt = choice.x === null ? -1 : data.columns.indexOf(choice.x)
  const nameOf = (row: readonly unknown[], index: number) => (xAt < 0 ? `Row ${index + 1}` : toLabel(row[xAt]))
  const names = data.rows.map(nameOf)
  const all = [...new Set(names)]
  const labels = all.slice(0, MAX_BARS)
  const place = new Map(labels.map((label, index) => [label, index]))
  const placeOf = new Map(data.rows.map((row, index) => [row, place.get(names[index]!)]))
  const { results, notes, isRepeated } = series(data, choice, looks, labels, (row) => placeOf.get(row))
  if (labels.length < all.length) notes.push(`Only the first ${labels.length} of ${all.length} names are shown.`)
  if (isRepeated) notes.push('Some names have several rows, which are added up.')
  return { results, labels, notes }
}

/** One value for each row, for bars of a single column. */
export function byRow({ columns, rows }: Rows, { x, y }: Choice, { look, columns: settings }: Looks = PLAIN): ChartData {
  const xAt = x === null ? -1 : columns.indexOf(x)
  const chosen = record<Record<string, ValueLook>>(look.resultCustomizations)
  const places = new Map<string, number>()
  const results = rows.slice(0, Math.ceil(MAX_BARS / Math.max(y.length, 1))).flatMap((row, index) =>
    y.map((name, order): TrendResult => {
      const value = xAt < 0 ? `Row ${index + 1}` : toLabel(row[xAt])
      const total = toNumber(row[columns.indexOf(name)])
      const { slot, color, format, label, showValues } = seriesLook(settings[name], 'bar')
      const key = valueKey(xAt < 0 ? value : row[xAt])
      if (!places.has(key)) places.set(key, places.size)
      const byValue = look.colorBarsByCategory === true && y.length === 1
      const own = byValue ? { slot: places.get(key)!, ...colorLook(chosen[key]?.customColor ?? chosen[key]?.color) } : { slot, color }
      return {
        label: y.length > 1 ? `${label ?? name} - ${value}` : value,
        order,
        breakdown_value: value,
        data: [],
        days: [],
        count: total ?? 0,
        aggregated_value: total,
        look: { ...(own.slot !== undefined && { slot: own.slot }), ...(own.color !== undefined && { color: own.color }), ...(format && { format }), ...(showValues !== undefined && { showValues }) },
      }
    }),
  )
  const isCut = results.length < rows.length * y.length
  return { results, interval: 'day', notes: isCut ? [`Only the first ${results.length} values are shown.`] : [] }
}

/** The text for the times of a column, in the form that is stored or in the usual one. */
export function writeTime(value: unknown, type: string | undefined, pattern: string | undefined, timezone: string): string {
  if (!isTime(type) || typeof value !== 'string' || Number.isNaN(Date.parse(value))) return toLabel(value)
  const usual = /^Date(32)?$/.test(inner(type ?? '')) ? 'MMM D, YYYY' : 'MMM D, HH:mm'
  return writeDate(parseBuckets([value], timezone)[0]!.wall, pattern || usual)
}

/** Parts of a whole: one for each name, or one for each column if there are several. */
export function parts({ columns, rows }: Rows, { x, y }: Choice, { columns: settings }: Looks = PLAIN): TrendResult[] {
  const made = new Map<string, TrendResult>()
  const [only] = y
  const xAt = x === null ? -1 : columns.indexOf(x)
  const isByName = y.length === 1 && xAt >= 0
  for (const row of rows) {
    for (const [order, name] of (isByName ? [only!] : y).entries()) {
      const label = isByName ? toLabel(row[xAt]) : name
      const { format, ...look } = seriesLook(settings[name], 'bar')
      const colors = isByName ? {} : { ...(look.slot !== undefined && { slot: look.slot }), ...(look.color !== undefined && { color: look.color }), ...(look.label !== undefined && { label: look.label }) }
      const one = made.get(label) ?? { label, order, breakdown_value: isByName ? label : null, data: [], days: [], count: 0, aggregated_value: 0, look: { ...colors, ...(format && { format }) } }
      one.count += toNumber(row[columns.indexOf(name)]) ?? 0
      one.aggregated_value = one.count
      made.set(label, one)
    }
  }
  return [...made.values()]
}
