import { expect, test } from 'vitest'

import type { PropertyFilter } from '@/components/property-filter'

import { addFilters, countFilters, lengthOf, readFilters, resolveDate, sameFilters } from './filters'

test('a time of the date picker is that of the project, wherever the browser is', () => {
  // Berlin is an hour before UTC in winter and two in summer, New York five and four behind.
  expect(resolveDate('2026-12-01T14:30:00', 'Europe/Berlin')).toBe('2026-12-01T13:30:00.000Z')
  expect(resolveDate('2026-07-01T14:30:00', 'Europe/Berlin')).toBe('2026-07-01T12:30:00.000Z')
  expect(resolveDate('2026-12-01T14:30', 'America/New_York')).toBe('2026-12-01T19:30:00.000Z')
  expect(resolveDate('2026-12-01 14:30:15', 'UTC')).toBe('2026-12-01T14:30:15.000Z')
  // Until 23:59 is until the end of the day, as without a time.
  expect(resolveDate('2026-12-01T23:59:00', 'Europe/Berlin', true)).toBe('2026-12-01T23:00:00.000Z')
  expect(resolveDate('2026-12-01', 'Europe/Berlin', true)).toBe('2026-12-01T23:00:00.000Z')
  // One that says its zone keeps it.
  expect(resolveDate('2026-12-01T14:30:00Z', 'Europe/Berlin')).toBe('2026-12-01T14:30:00.000Z')
  expect(resolveDate('2026-12-01T14:30:00+05:00', 'Europe/Berlin')).toBe('2026-12-01T09:30:00.000Z')
})

test('without a length the usual one counts, and 0 is none', () => {
  expect(lengthOf({})).toEqual({ min: 5, max: undefined, active: true })
  expect(lengthOf({ min: 0 })).toEqual({ min: undefined, max: undefined, active: undefined })
  expect(lengthOf({ max: 60 })).toEqual({ min: undefined, max: 60, active: undefined })
})

test('filters are read from an address that anybody can write', () => {
  const read = readFilters({
    match: 'some',
    levels: ['error', 'debug'],
    clicks: '3',
    source: 'tv',
    event_filters: [5, {}, { event: 'paid', other: 1 }, { action: '7', name: 'Signed up', properties: [{ type: 'event', key: 'a' }, 'x'] }],
  })
  expect(read).toMatchObject({ levels: ['error'], clicks: 3 })
  expect(read.match).toBeUndefined()
  expect(read.source).toBeUndefined()
  expect(read.event_filters).toEqual([{ event: 'paid' }, { action: 7, name: 'Signed up', properties: [{ type: 'event', key: 'a' }] }])
})

test('filters are added, counted and compared', () => {
  const plan: PropertyFilter = { type: 'person', key: 'plan', operator: 'exact', value: ['pro'] }
  const all = addFilters({ events: ['paid'], properties: [plan] }, { events: ['paid', 'left'], properties: [plan], url: '/a' })
  expect(all).toMatchObject({ events: ['paid', 'left'], properties: [plan], url: '/a' })
  expect(countFilters(all)).toBe(4)
  // The usual ones and the order are no filters.
  expect(countFilters({ from: '-7d', order: 'duration', match: 'any' })).toBe(0)
  expect(sameFilters({ url: 'a', from: '-3d' }, { from: '-3d', url: 'a', to: undefined })).toBe(true)
  expect(sameFilters({ url: 'a' }, { url: 'b' })).toBe(false)
})
