import type { Interval, TrendResult } from '@/charts'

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

const toNumber = (value: unknown): number | null => {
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

/** One series for each Y column and value of the breakdown, over time. */
export function overTime({ columns, rows }: Rows, { x, y, breakdown }: Choice): ChartData {
  const at = (name: string | null) => (name === null ? -1 : columns.indexOf(name))
  const [xAt, splitAt] = [at(x), at(breakdown)]
  const times = [...new Set(rows.map((row) => row[xAt]).filter((time) => typeof time === 'string'))]
  times.sort((a, b) => Date.parse(a) - Date.parse(b))
  const interval = intervalOf(times)
  const hasDays = !['hour', 'minute', 'second'].includes(interval)
  const days = times.map((time) => (hasDays ? time.slice(0, 10) : time))
  const place = new Map(times.map((time, index) => [time, index]))
  const series = new Map<string, TrendResult>()
  let isRepeated = false
  let left = 0
  for (const [order, name] of y.entries()) {
    const valueAt = at(name)
    for (const row of rows) {
      const index = place.get(row[xAt] as string)
      if (index === undefined) continue
      const value = splitAt < 0 ? null : toLabel(row[splitAt])
      const key = JSON.stringify([order, value])
      let one = series.get(key)
      if (!one) {
        if (series.size >= MAX_SERIES) {
          left++
          continue
        }
        const label = value === null ? name : y.length > 1 ? `${name} - ${value}` : value
        one = { label, order, breakdown_value: value, days, data: days.map(() => null), count: 0 }
        series.set(key, one)
      }
      if (one.data[index] !== null) isRepeated = true
      one.data[index] = toNumber(row[valueAt])
    }
  }
  const results = [...series.values()]
  for (const one of results) one.count = one.data.reduce<number>((sum, value) => sum + (value ?? 0), 0)
  const notes = []
  if (left > 0) notes.push(`Only the first ${MAX_SERIES} series are shown.`)
  if (isRepeated) notes.push('Some times have several rows, of which the last is shown. Pick a column to split by.')
  return { results, interval, notes }
}

/** One value for each row, for bars and slices. */
export function byRow({ columns, rows }: Rows, { x, y }: Choice): ChartData {
  const xAt = x === null ? -1 : columns.indexOf(x)
  const results = rows.slice(0, Math.ceil(MAX_BARS / Math.max(y.length, 1))).flatMap((row, index) =>
    y.map((name, order): TrendResult => {
      const value = xAt < 0 ? `Row ${index + 1}` : toLabel(row[xAt])
      const total = toNumber(row[columns.indexOf(name)])
      return {
        label: y.length > 1 ? `${name} - ${value}` : value,
        order,
        breakdown_value: value,
        data: [],
        days: [],
        count: total ?? 0,
        aggregated_value: total,
      }
    }),
  )
  const isCut = results.length < rows.length * y.length
  return { results, interval: 'day', notes: isCut ? [`Only the first ${results.length} values are shown.`] : [] }
}
