import { beforeEach, expect, test, vi } from 'vitest'

import type { Comment } from '@/features/discussion/api'

import type { Playlist, Recording, SessionEvent, TriggerGroup } from './api'
import { fromItem } from './add-filter'
import { chipsOf, describeLength } from './chips'
import { filterCollections, firstUnwatched } from './collections'
import { countFilters, lengthOf } from './filters'
import { formatMoment } from './format'
import { kioskFilters } from './kiosk'
import { eventKind, networkKind, pauseEntries, type Sources, tabEntries, toEntries } from './player/entries'
import type { Item } from './player/events'
import type { NetworkRequest } from './player/logs'
import { isWebAddress, pageAt, pagesOf } from './player/pages'
import { nearest } from './player/timeline'
import { toPages } from './player/waterfall'
import { forgetPreferences, preferences, setPreferences, toggled } from './preferences'
import { nextOf } from './queue'
import { remarksOf } from './remarks'
import { fitsAny, isBadPattern, MASKING, maskingOf, recordsAll, toBody, toValues } from './settings'
import { readClock } from './sharing'
import { flagName, fromDraft, fromTriggers, newDraft, problemOf, toDraft } from './trigger-groups'

beforeEach(forgetPreferences)

const item = (type: number, timestamp: number, data: unknown, windowId = 'a'): Item => ({ windowId, event: { type, timestamp, data } })
const request = (fields: Partial<NetworkRequest>): NetworkRequest => ({
  id: 0,
  time: 0,
  method: 'GET',
  url: 'https://example.com/a',
  status: 200,
  duration: 10,
  bytes: null,
  kind: 'fetch',
  details: {},
  ...fields,
})

test('the next recording is the one below or above', () => {
  const rows = [{ id: 'a' }, { id: 'b' }, { id: 'c' }]
  expect(nextOf(rows, 'b', 'older')?.id).toBe('c')
  expect(nextOf(rows, 'b', 'newer')?.id).toBe('a')
  expect(nextOf(rows, 'c', 'older')).toBeUndefined()
  expect(nextOf(rows, undefined, 'older')?.id).toBe('a')
  // One that is not in the list has no neighbour.
  expect(nextOf(rows, 'x', 'older')).toBeUndefined()
})

test('choices are remembered, and nonsense in the store is not used', () => {
  setPreferences({ speed: 4, hideViewed: 'mine' })
  forgetPreferences()
  expect(preferences()).toMatchObject({ speed: 4, hideViewed: 'mine', skips: true })
  localStorage.setItem('replay preferences', JSON.stringify({ speed: 'fast', autoplay: 'sideways', events: [1], skips: false }))
  forgetPreferences()
  expect(preferences()).toMatchObject({ speed: 1, autoplay: 'older', skips: false })
  expect(preferences().events).toHaveLength(5)
  localStorage.setItem('replay preferences', '{')
  forgetPreferences()
  expect(preferences().speed).toBe(1)
  expect(toggled(['a', 'b'], 'a')).toEqual(['b'])
  expect(toggled(['a'], 'b')).toEqual(['a', 'b'])
})

test('comments with a time are moments, answers are not', () => {
  const comment = (id: string, content: string, item_time: string | null, source_comment: string | null = null) =>
    ({ id, content, item_time, source_comment, created_by: null, created_at: '2026-12-01T00:00:00Z' }) as unknown as Comment
  const at = (seconds: number) => new Date(seconds * 1000).toISOString()
  const remarks = remarksOf([comment('b', '🎉', at(10)), comment('a', 'Here', at(3)), comment('c', 'An answer', null, 'a'), comment('d', 'All of it', null)])
  expect(remarks.map(({ id, time, isEmoji }) => [id, time, isEmoji])).toEqual([
    ['d', null, false],
    ['a', 3000, false],
    ['b', 10_000, true],
  ])
})

test('events, console, requests and pauses are one list in the order of time', () => {
  const event = (uuid: string, name: string, time: number): SessionEvent => ({ uuid, event: name, time, url: '', text: '' })
  const sources: Sources = {
    events: [event('1', '$pageview', 1), event('2', 'paid', 9)],
    lines: [{ id: 0, time: 5, level: 'error', text: 'Oops', trace: [] }, { id: 1, time: 6, level: 'info', text: 'Fine', trace: [] }],
    requests: [request({ id: 3, time: 4 }), request({ id: 4, time: 7, kind: 'script', url: 'https://example.com/a.js' })],
    remarks: [],
    tabs: tabEntries([item(5, 8, { tag: 'window hidden' }), item(5, 8, { tag: 'other' })]),
    pauses: pauseEntries([{ windowId: 'a', start: 10, end: 9000, isActive: false }, { windowId: 'a', start: 9000, end: 9100, isActive: false }]),
  }
  sources.events[1]!.primary = '€ 24.00'
  const choice = { events: ['pageview', 'custom'], console: ['error'], network: ['fetch'], comments: true } as const
  expect(toEntries(sources, choice, '').map(({ id }) => id)).toEqual(['event-1', 'network-3', 'console-0', 'tab-0', 'event-2', 'pause-10'])
  expect(toEntries(sources, { ...choice, events: [] }, 'oops').map(({ id }) => id)).toEqual(['console-0'])
  // The value that says most about an event is found as well.
  expect(toEntries(sources, choice, '24.00').map(({ id }) => id)).toEqual(['event-2'])
})

test('kinds of events and requests', () => {
  expect(['$pageview', '$rageclick', '$exception', '$identify', 'paid'].map(eventKind)).toEqual(['pageview', 'autocapture', 'exceptions', 'posthog', 'custom'])
  const kindOf = (kind: string, url = 'https://example.com/x') => networkKind({ kind, url })
  expect([kindOf('xmlhttprequest'), kindOf('navigation'), kindOf('script'), kindOf('img'), kindOf('link', 'https://example.com/a.css?v=1'), kindOf('beacon')]).toEqual([
    'fetch',
    'doc',
    'js',
    'img',
    'css',
    'other',
  ])
})

test('the page of a window at a time', () => {
  const pages = pagesOf([
    item(4, 0, { href: 'https://example.com/a' }),
    item(4, 5, { href: 'https://example.com/a' }),
    item(5, 10, { tag: '$url_changed', payload: { href: 'https://example.com/b' } }),
    item(4, 12, { href: 'https://example.com/c' }, 'b'),
    item(4, 13, { href: 'about:blank' }),
  ])
  expect(pages.map(({ url }) => url.at(-1))).toEqual(['a', 'b', 'c'])
  expect(pageAt(pages, 'a', 9)).toBe('https://example.com/a')
  expect(pageAt(pages, 'a', 99)).toBe('https://example.com/b')
  expect(pageAt(pages, 'b', 1)).toBe('https://example.com/c')
  expect(pageAt([], null, 1)).toBeNull()
  expect(isWebAddress('javascript:alert(1)')).toBe(false)
})

test('the mark near the pointer, errors first', () => {
  const markers = [{ time: 100, isError: false }, { time: 108, isError: true }, { time: 300, isError: false }]
  expect(nearest(markers, 101, 10)).toBe(markers[1])
  expect(nearest(markers, 295, 10)).toBe(markers[2])
  expect(nearest(markers, 200, 10)).toBeNull()
})

test('the waterfall has a part for each page', () => {
  const pages = toPages([
    request({ id: 1, time: 0, duration: 50, kind: 'navigation', url: 'https://example.com/one' }),
    request({ id: 2, time: 10, duration: 100 }),
    request({ id: 3, time: 500, duration: null, kind: 'navigation', url: 'https://example.com/two' }),
  ])
  expect(pages.map(({ start, end, url, requests }) => [start, end, url, requests.length])).toEqual([
    [0, 110, 'https://example.com/one', 2],
    [500, 500, 'https://example.com/two', 1],
  ])
})

test('times are typed and shown in several ways', () => {
  expect([readClock('1:23'), readClock('1:02:03'), readClock('83'), readClock('1:x'), readClock('')]).toEqual([83, 3723, 83, null, null])
  const start = Date.parse('2026-12-01T10:00:00Z')
  expect(formatMoment(start + 65_000, start, 'relative')).toBe('1:05')
  expect(formatMoment(start + 65_000, start, 'utc')).toBe('10:01:05')
  expect(formatMoment(start + 65_000, start, 'device', 'Europe/Berlin')).toBe('11:01:05')
})

test('the usual length is only there until somebody chooses one', () => {
  expect(lengthOf({})).toEqual({ min: 5, max: undefined, active: true })
  expect(lengthOf({ min: 0 })).toEqual({ min: undefined, max: undefined, active: undefined })
  expect(lengthOf({ max: 60 })).toMatchObject({ min: undefined, max: 60 })
  expect(countFilters({ from: '-1h', order: 'duration' })).toBe(0)
  expect(describeLength({})).toBe('Active time > 5 s')
  expect(describeLength({ min: 0 })).toBe('Any length')
})

test('what is picked becomes a filter, or asks for its value', () => {
  expect(fromItem({ group: 'events', name: 'paid', value: 'paid' })).toEqual({ filters: { events: ['paid'] } })
  expect(fromItem({ group: 'actions', name: 'Bought', value: 7 })).toEqual({ filters: { event_filters: [{ action: 7, name: 'Bought' }] } })
  expect(fromItem({ group: 'recordings', name: 'visited_page', value: 'visited_page' })).toMatchObject({ open: { key: '$current_url' } })
  expect(fromItem({ group: 'recordings', name: 'comment_text', value: 'comment_text' })).toEqual({ filters: { commented: true } })
  expect(fromItem({ group: 'recordings', name: 'click_count', value: 'click_count' })).toEqual({ filters: { clicks: 1 } })
  expect(fromItem({ group: 'recordings', name: 'mouse_activity_count', value: 'mouse_activity_count' })).toEqual({ filters: { mouse: 1 } })
})

test('taking away one of several filters leaves the others', () => {
  const chips = chipsOf({ events: ['a', 'b'], errors: true, min: 60 })
  expect(chips.map(({ key }) => key)).toEqual(['length', 'event 0 a', 'event 1 b', 'levels'])
  expect(chips[1]?.remove).toEqual({ events: ['b'] })
  expect(chipsOf({ comment: 'pay' })).toMatchObject([{ text: 'A comment contains “pay”', remove: { commented: undefined, comment: undefined } }])
  expect(chipsOf({ mouse: 40 })).toMatchObject([{ text: 'At least 40 mouse events', remove: { mouse: undefined } }])
  expect(chipsOf({ events: ['a'] })[0]?.remove).toEqual({ events: undefined })
})

test('collections are searched by all that is set', () => {
  const playlist = (short_id: string, fields: Partial<Playlist>): Playlist => ({
    short_id,
    name: short_id,
    description: '',
    filters: {},
    recording_count: 0,
    created_by: 1,
    created_at: '2026-12-01T00:00:00Z',
    ...fields,
  })
  const all = [playlist('Pay', { pinned: true }), playlist('Other', { description: 'About pay', created_by: 2, updated_at: '2026-12-20T00:00:00Z' })]
  const found = (change: object) =>
    filterCollections(all, { search: '', isPinned: false, creator: null, from: null, to: null, ...change }).map(({ short_id }) => short_id)
  expect(found({ search: ' PAY ' })).toEqual(['Pay', 'Other'])
  expect(found({ isPinned: true })).toEqual(['Pay'])
  expect(found({ creator: '2' })).toEqual(['Other'])
  expect(found({ from: Date.parse('2026-12-10T00:00:00Z') })).toEqual(['Other'])
  const rows = [{ id: 'a', viewed: true }, { id: 'b', viewed: false }] as Recording[]
  expect(firstUnwatched(rows)).toBe('b')
  expect(firstUnwatched(rows.slice(0, 1))).toBe('a')
  expect(firstUnwatched([])).toBeUndefined()
})

test('the kiosk asks for a flag only with its value', () => {
  expect(kioskFilters({})).toEqual({ from: '-30d', min: 5, active: true })
  expect(kioskFilters({ page: '/pay', flag: 'new', variant: 'test', min: 0 })).toMatchObject({
    min: 0,
    properties: [
      { key: '$current_url', operator: 'icontains', value: '/pay' },
      { key: '$feature/new', operator: 'exact', value: ['test'] },
    ],
  })
  expect(kioskFilters({ flag: 'new' })).not.toHaveProperty('properties')
})

test('settings send only what was changed, and keep what they do not know', () => {
  const saved = {
    session_recording_opt_in: true,
    replay_retention_days: 90,
    settings: {
      session_recording_sample_rate: '0.25',
      session_recording_masking_config: { maskAllInputs: false, maskTextSelector: '.a', blockSelector: '.b', mobile: { maskAllText: true } },
    },
  }
  expect(toValues(saved)).toMatchObject({ enabled: true, retention: '90', sample: '25', maskInputs: false, maskText: '.a', blocked: '.b', mobileText: true })
  expect(toBody({ sample: '100', minimum: '2.5', maskText: '', mobileImages: true, domains: ['https://a.example'] }, saved)).toEqual({
    settings: {
      session_recording_sample_rate: null,
      session_recording_minimum_duration_milliseconds: 2500,
      session_recording_masking_config: { maskAllInputs: false, blockSelector: '.b', mobile: { maskAllText: true, maskAllImages: true } },
      recording_domains: ['https://a.example'],
    },
  })
  expect(toBody({ canvas: true }, { settings: { session_replay_config: { record_canvas: false, other: 1 } as object } })).toEqual({
    settings: { session_replay_config: { record_canvas: true, other: 1 } },
  })
  expect(toBody({ sample: '12.5' }, saved).settings?.session_recording_sample_rate).toBe('0.125')
  expect(toBody({ ...MASKING.total }, {}).settings?.session_recording_masking_config).toEqual({ maskAllInputs: true, maskTextSelector: '*', blockSelector: 'img' })
  expect(maskingOf(toValues({}))).toBe('normal')
  expect(maskingOf({ maskInputs: true, maskText: '.a', blocked: '' })).toBeNull()
})

test('patterns are tried as the SDK does it', () => {
  expect([isBadPattern('('), isBadPattern('/pay')]).toEqual([true, false])
  expect(fitsAny(['(', '^https://a'], 'https://a.example/x')).toBe(true)
  expect(fitsAny(['/pay$'], 'https://a.example/pay?x=1')).toBe(false)
  const values = toValues({ settings: { session_recording_trigger_match_type_config: 'any', session_recording_event_trigger_config: ['a'] } })
  expect(recordsAll(values)).toBe(true)
  expect(recordsAll({ ...values, sample: '50' })).toBe(false)
})

test('trigger groups of PostHog are changed without losing anything', () => {
  const group = {
    id: 'g',
    name: 'Pay',
    sampleRate: 0.5,
    minDurationMs: 2000,
    later: true,
    conditions: { matchType: 'any', events: ['paid', { name: 'tried' }], urls: [{ url: '/pay', matching: 'regex' }], flag: { id: 3, key: 'new' }, properties: [1] },
  } as TriggerGroup
  const draft = toDraft(group)
  expect(draft).toMatchObject({ sample: '50', minimum: '2', match: 'any', urls: ['/pay'], events: [{ name: 'paid' }, { name: 'tried' }] })
  expect(fromDraft(draft, group)).toEqual({ ...group, conditions: { ...group.conditions, events: [{ name: 'paid' }, { name: 'tried' }] } })
  expect(fromDraft({ ...draft, minimum: '0', flag: null, urls: [], events: [] }, group)).toEqual({
    id: 'g',
    name: 'Pay',
    sampleRate: 0.5,
    later: true,
    conditions: { matchType: 'any', properties: [1] },
  })
  expect([flagName('a'), flagName({ key: 'b' }), flagName(''), flagName(null)]).toEqual(['a', 'b', null, null])
})

test('a group says why it cannot be saved', () => {
  const draft = { ...newDraft(), name: 'Pay' }
  expect(problemOf(draft)).toBeUndefined()
  expect(problemOf({ ...draft, name: ' ' })).toContain('name')
  expect(problemOf({ ...draft, sample: '101' })).toContain('percent')
  expect(problemOf({ ...draft, minimum: '31' })).toContain('seconds')
  const withFilter = (operator: 'exact' | 'is_set', value?: string[]) => ({
    ...draft,
    events: [{ name: 'paid', properties: [{ type: 'event' as const, key: 'plan', operator, ...(value && { value }) }] }],
  })
  expect(problemOf(withFilter('exact', ['pro']))).toBeUndefined()
  expect(problemOf(withFilter('exact'))).toContain('not finished')
  expect(problemOf(withFilter('is_set'))).toContain('do not know')
})

test('groups that are made of the older conditions record the same', () => {
  vi.stubGlobal('crypto', { randomUUID: () => 'id' })
  const values = { ...toValues({}), sample: '10', minimum: '3', events: ['paid'] }
  expect(fromTriggers(values)).toEqual([
    { id: 'id', name: 'Migrated trigger conditions', sampleRate: 0.1, minDurationMs: 3000, conditions: { matchType: 'all', events: [{ name: 'paid' }] } },
  ])
  // With "any", the share counts beside the event.
  expect(fromTriggers({ ...values, match: 'any' })).toMatchObject([
    { sampleRate: 1, conditions: { matchType: 'any', events: [{ name: 'paid' }] } },
    { sampleRate: 0.1, conditions: { matchType: 'all' } },
  ])
})
