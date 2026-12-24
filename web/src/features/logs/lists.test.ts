import { expect, test } from 'vitest'

import type { Alert } from '@/features/alerts/api'

import type { Operation, SamplingRule, Span } from './api'
import { moved, valueOf } from './columns'
import { describeRule, NEW_RULE, ruleProblem, toRule, toRuleDraft } from './drop-rules'
import { choiceOf, cycle, withFilter } from './filter-list'
import { formatBucket, formatNanos, nextBucket } from './format'
import { bucketsOf } from './latency'
import { describeTrigger, problemOf, toDraft, toInput } from './log-alerts'
import { makeLog } from './mock'
import { compareOperations } from './operations'
import { changeOf } from './patterns'
import { fromSpanViewColumns, toSpanViewColumns } from './span-columns'
import { between, describeRange, earlier, readTime, zoom } from './time-range'
import { toCalls, toOperations, toTree, visible } from './tree'
import { fromOldLogs, fromOldTraces, fromTracesView, fromView, fromViewColumns, toTracesView, toView, toViewColumns } from './views'

const NOW = Date.parse('2026-12-24T12:00:00Z')

test('zooms and shifts times', () => {
  expect(zoom({ date_from: '-1h', date_to: null }, 2)).toEqual({ date_from: '-2h', date_to: null })
  expect(zoom({ date_from: '-1h', date_to: null }, 0.5)).toEqual({ date_from: '-30M', date_to: null })
  expect(zoom({ date_from: '-1M', date_to: null }, 0.5)).toEqual({ date_from: '-1M', date_to: null })
  const hour = between(NOW - 3 * 3_600_000, NOW - 2 * 3_600_000)
  expect(zoom(hour, 2, NOW)).toEqual(between(NOW - 3.5 * 3_600_000, NOW - 1.5 * 3_600_000))
  expect(earlier({ date_from: '-1h', date_to: null }, 'previous', NOW)).toEqual(between(NOW - 7_200_000, NOW - 3_600_000))
  expect(earlier({ date_from: '-1h', date_to: null }, 'day', NOW)).toEqual(between(NOW - 90_000_000, NOW - 86_400_000))
})

test('reads and writes times that somebody typed', () => {
  const utc = (local: string) => new Date(`${local}:00Z`)
  expect(readTime('-30M', utc)).toBe('-30M')
  expect(readTime('now', utc)).toBeNull()
  expect(readTime('2026-12-24 14:03', utc)).toBe('2026-12-24T14:03:00.000Z')
  expect(readTime('2026-12-24 14:03:07', utc)).toBe('2026-12-24T14:03:07.000Z')
  expect(readTime('yesterday-ish', utc)).toBeUndefined()
  expect(describeRange({ date_from: '-15M', date_to: null }, 'UTC')).toBe('Last 15 minutes')
  expect(describeRange(between(NOW, NOW + 300_000), 'UTC')).toBe('24 Dec 12:00 – 12:05')
})

test('filters on the same attribute are merged, and a value is never on both sides', () => {
  const one = { key: 'env', type: 'log_attribute' as const, operator: 'exact', value: ['a'] }
  const both = withFilter([one], { ...one, value: ['b'] })
  expect(both).toEqual([{ ...one, value: ['a', 'b'] }])
  expect(withFilter(both, { ...one, operator: 'is_not', value: ['a'] })).toEqual([
    { ...one, value: ['b'] },
    { ...one, operator: 'is_not', value: ['a'] },
  ])
  let filters = cycle([], 'env', 'log_attribute', 'a')
  expect(choiceOf(filters, 'env', 'log_attribute', 'a')).toBe('include')
  filters = cycle(filters, 'env', 'log_attribute', 'a')
  expect(choiceOf(filters, 'env', 'log_attribute', 'a')).toBe('exclude')
  expect(cycle(filters, 'env', 'log_attribute', 'a')).toEqual([])
})

test('reads and writes views of PostHog', () => {
  const filter = { key: 'n', type: 'log_attribute', operator: 'exact', value: 7 }
  const group = (type: string, values: unknown[]) => ({ type, values: [{ type, values }] })
  const view = { severityLevels: ['error', 'odd'], serviceNames: [], searchTerm: 'x', dateRange: { date_from: '-7d' } }
  expect(fromView({ ...view, filterGroup: group('AND', [filter, filter]) })).toMatchObject({
    from: '-7d',
    q: 'x',
    levels: ['error'],
    services: undefined,
    filters: [{ ...filter, value: ['7'] }, { ...filter, value: ['7'] }],
  })
  expect(fromView({ ...view, filterGroup: group('OR', [filter, filter]) })).toBeNull()
  const search = { from: '-1d', to: undefined, q: 'a', levels: ['warn' as const], services: ['shop'], order: 'earliest' as const }
  expect(fromView(toView(search))).toMatchObject(search)
  const columns = [{ id: 'service', width: 200 }, { id: 'attributes.http.route', name: 'Route' }]
  expect(fromViewColumns(toViewColumns(columns))).toEqual(columns)
  const traces = { q: 'pay', show: 'traces' as const, order: 'duration' as const, ascending: true }
  expect(fromTracesView(toTracesView(traces))).toMatchObject(traces)
  expect(fromSpanViewColumns(toSpanViewColumns([{ id: 'name' }, { id: 'attributes.db', width: 90 }]))).toEqual([{ id: 'name' }, { id: 'attributes.db', width: 90 }])
})

test('old addresses lead to the same place', () => {
  expect(fromOldLogs({ q: 'ours' })).toBeNull()
  expect(fromOldLogs({ activeTab: 'alerts', alertId: 'x' })).toEqual({ page: 'alerts', alert: 'x' })
  expect(fromOldLogs({ savedView: 'abc', linkToLogId: 'id' })).toMatchObject({ page: 'logs', search: { saved: 'abc', open: 'id' } })
  expect(fromOldTraces({ trace: 'T' })).toBeNull()
  expect(fromOldTraces({ view: 'operations', dateRange: '{"date_from":"-3h"}' })).toMatchObject({ show: 'operations', from: '-3h' })
})

test('columns read values from the log', () => {
  const log = makeLog(1, { body: '{"user":{"id":7}}', attributes: { 'http.route': '/a' } })
  expect(valueOf(log, 'body.user.id')).toBe('7')
  expect(valueOf(log, 'body.user.gone.x')).toBe('')
  expect(valueOf(log, 'attributes.http.route')).toBe('/a')
  expect(valueOf(log, 'trace_id')).toBe('')
  expect(moved(['a', 'b', 'c'], 2, -2)).toEqual(['c', 'a', 'b'])
  expect(moved(['a', 'b'], 0, -1)).toEqual(['a', 'b'])
})

test('a drop rule comes back from its form as it was', () => {
  const filters = [{ key: 'http.route', type: 'log_attribute' as const, operator: 'exact', value: ['/health'] }]
  const more = { id: 'a', source: 'logs' as const, scope_path_pattern: null, dropped_24h: 0 }
  for (const draft of [
    { ...NEW_RULE, name: 'Drop', filters },
    { ...NEW_RULE, name: 'Limit', action: 'limit' as const, unit: 'kb' as const, limit: '50', service: 'shop' },
    { ...NEW_RULE, name: 'Levels', action: 'levels' as const, keep: { DEBUG: '0', INFO: '12.5', WARN: '100', ERROR: '100' } },
  ]) {
    expect(ruleProblem(draft)).toBeNull()
    expect(toRuleDraft({ ...toRule(draft), ...more })).toEqual(draft)
  }
  expect(ruleProblem({ ...NEW_RULE, name: 'All' })).toContain('drop everything')
  const strange: SamplingRule = { ...toRule({ ...NEW_RULE, name: 'x' }), ...more, config: { patterns: ['^/a'] } }
  expect(toRuleDraft(strange)).toBeNull()
  expect(describeRule({ ...toRule({ ...NEW_RULE, name: 'x', action: 'limit' }), ...more })).toBe('At most 100 logs per second')
})

test('an alert counts logs, or bad checks if there are several', () => {
  const draft = { ...toDraft(null, {}, 'me'), name: 'Errors', threshold: '10' }
  const bounds = (change: Partial<typeof draft>) => toInput({ ...draft, ...change }, 1, null).threshold?.configuration.bounds
  expect(bounds({})).toEqual({ lower: null, upper: 10 })
  expect(bounds({ operator: 'below' })).toEqual({ lower: 10, upper: null })
  expect(bounds({ periods: '3', datapoints: '2' })).toEqual({ lower: null, upper: 1 })
  expect(problemOf({ ...draft, periods: '2', datapoints: '3' })).not.toBeNull()
  expect(problemOf({ ...draft, threshold: '' })).not.toBeNull()
  expect(toInput(draft, 1, null).calculation_interval).toBe('real_time')
  // A new one also tells when it is over, unless somebody turns that off.
  const saved = (tellEnd: boolean) => ({ ...toInput({ ...draft, tellEnd }, 1, null), subscribed_users: [] }) as unknown as Alert
  expect(toInput(draft, 1, null).config).toMatchObject({ once: true, notify_on_end: true })
  expect([true, false].map((tellEnd) => toDraft(saved(tellEnd), {}, 'me').tellEnd)).toEqual([true, false])
  const old = saved(true)
  delete old.config?.notify_on_end
  expect(toDraft(old, {}, 'me').tellEnd).toBe(false)
  expect(describeTrigger({ operator: 'below', threshold: 5, windowMinutes: 60, datapoints: 2, periods: 3, everyMinutes: 15 })).toBe(
    'Fewer than 5 logs in 1 hour, in 2 of 3 checks',
  )
})

test('says how a pattern changed', () => {
  expect([changeOf(5, 0), changeOf(0, 5), changeOf(10, 5), changeOf(5, 10), changeOf(100, 101)].map(({ label }) => label)).toEqual([
    'New',
    'Gone',
    '×2.0 ↑',
    '×2.0 ↓',
    'Same',
  ])
})

test('compares operations by p95, if there are enough of them', () => {
  const one = (name: string, count: number, p95: number) => ({ service_name: 's', name, count, error_count: 0, p95_duration_nano: p95 }) as Operation
  const rows = compareOperations(
    [one('slow', 50, 200), one('fast', 50, 50), one('few', 3, 900), one('even', 50, 105), one('added', 50, 1)],
    [one('slow', 50, 100), one('fast', 50, 100), one('few', 3, 100), one('even', 50, 100), one('left', 50, 1)],
  )
  expect(rows.map(({ verdict }) => verdict)).toEqual(['regressed', 'improved', 'same', 'same', 'new', 'gone'])
})

test('a tree of spans keeps strange ones', () => {
  const span = (span_id: string, parent_span_id: string) =>
    ({ uuid: span_id, span_id, parent_span_id, timestamp: '2026-01-01T00:00:00Z', duration_nano: 1e6 }) as Span
  // One without its parent, one that is its own parent, and two in a circle.
  const spans = [span('a', '0'), span('b', 'a'), span('c', 'gone'), span('d', 'd'), span('e', 'f'), span('f', 'e'), span('g', 'b')]
  const { rows } = toTree(spans)
  expect(rows.map(({ span: { span_id }, depth, below }) => [span_id, depth, below])).toEqual([
    ['a', 0, 2],
    ['b', 1, 1],
    ['g', 2, 0],
    ['c', 0, 0],
    ['d', 0, 0],
    ['e', 0, 1],
    ['f', 1, 0],
  ])
  expect(visible(rows, new Set(['a'])).map((row) => row.span.span_id)).toEqual(['a', 'c', 'd', 'e', 'f'])
})

test('adds up equal calls of a trace', () => {
  const span = (id: string, parent: string, name: string, duration: number, self: number) =>
    ({ uuid: id, span_id: id, parent_span_id: parent, name, service_name: 's', status_code: 0, timestamp: '2026-01-01T00:00:00Z', duration_nano: duration, self_time_nano: self }) as Span
  const spans = [span('1', '0', 'request', 100, 10), span('2', '1', 'query', 30, 30), span('3', '1', 'query', 40, 40), span('4', '1', 'render', 20, 20)]
  const calls = toCalls(toTree(spans).rows)
  expect(calls.map(({ name, depth, below, count, total }) => [name, depth, below, count, total])).toEqual([
    ['request', 0, 2, 1, 100],
    ['query', 1, 0, 2, 70],
    ['render', 1, 0, 1, 20],
  ])
  expect(toOperations(spans).map(({ name, self }) => [name, self])).toEqual([['query', 70], ['render', 20], ['request', 10]])
})

test('writes durations and their buckets', () => {
  expect([500, 1500, 2.5e6, 420e6, 1.25e9, 90e9].map(formatNanos)).toEqual(['500 ns', '1.50 µs', '2.50 ms', '420 ms', '1.25 s', '1 min 30 s'])
  expect([1, 2, 5, 10, 20, 50].map(nextBucket)).toEqual([2, 5, 10, 20, 50, 100])
  expect(formatBucket(5e6)).toBe('5ms')
  expect(bucketsOf([1e6, 1e7])).toEqual([1e6, 2e6, 5e6, 1e7])
})
