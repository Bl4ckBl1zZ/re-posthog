import { expect, test } from 'vitest'

import { readSavedFilter } from '@/features/replay/saved'

import { readEvents, readExperiments, readIssues, readLogs, readRecordings, readSavedView, readSurvey } from './settings'

const chosen = { widgetFilters: { a: { filterId: 'a', propertyName: 'env', optionId: 'o', operator: 'exact', value: 'live' } } }
const env = { type: 'event', key: 'env', operator: 'exact', value: ['live'] }

test('without settings each list is as in PostHog', () => {
  expect(readRecordings({})).toEqual({
    value: { search: { filters: { from: '-7d', order: 'start_time', direction: 'desc' }, limit: 10, properties: [] }, withoutTests: undefined, savedFilter: undefined },
    unknown: [],
  })
  expect(readIssues(undefined).value).toMatchObject({ limit: 10, query: { order_by: 'occurrences', ascending: false, status: 'active', date_range: { date_from: '-7d' } } })
  expect(readEvents({}).value).toMatchObject({ limit: 25, filters: { event: null, range: { date_from: '-24h' } } })
  expect(readExperiments({}).value).toEqual({ archived: false, order: '-created_at', limit: 10 })
  expect(readSurvey({}).value).toEqual({ id: undefined, from: null, limit: 10 })
  expect(readLogs({}).value).toMatchObject({ limit: 50, wrap: false, isLocal: false, filter: { dateRange: { date_from: '-1h' } } })
})

test('settings of the widget are used', () => {
  const list = { limit: 5, orderDirection: 'ASC', dateRange: { date_from: '-30M' }, filterTestAccounts: false, ...chosen }
  expect(readRecordings({ ...list, orderBy: 'recording_duration', collectionId: 'abc' })).toEqual({
    value: {
      search: { filters: { from: '-30M', order: 'duration', direction: 'asc' }, limit: 5, properties: [env], playlist: 'abc' },
      withoutTests: false,
      savedFilter: undefined,
    },
    unknown: [],
  })
  const issues = readIssues({ ...list, orderBy: 'users', status: 'all', assignee: { type: 'user', id: '7' } })
  expect(issues.unknown).toEqual([])
  expect(issues.value).toMatchObject({ limit: 5, withoutTests: false, query: { order_by: 'users', ascending: true, status: null, assignee: 7, filters: [env] } })
  const plan = { key: 'plan', type: 'person', operator: 'is_not', value: ['free'] }
  const { limit, dateRange } = list
  expect(readEvents({ limit, dateRange, ...chosen, eventName: 'paid', properties: [plan] })).toMatchObject({ value: { filters: { event: 'paid', properties: [plan, env] } }, unknown: [] })
  expect(readExperiments({ status: 'running', createdBy: 3, orderBy: 'name', orderDirection: 'ASC' }).value).toEqual({
    archived: false, status: 'running', created_by_id: 3, order: 'name', limit: 10,
  })
})

test('what is not understood is named, and never left out in silence', () => {
  const unknown = (read: { unknown: string[] }) => read.unknown
  expect(unknown(readRecordings({ orderBy: 'cost', shape: 'round', limit: -1, dateRange: { date_from: 'soon', date_to: '-1d' } })).toSorted()).toEqual(
    ['dateRange.date_from', 'dateRange.date_to', 'limit', 'orderBy', 'shape'],
  )
  expect(unknown(readRecordings({ widgetFilters: { a: { value: 1 } } }))).toEqual(['widgetFilters'])
  expect(unknown(readIssues({ status: 'pending_release', assignee: { type: 'role', id: 'x' }, orderBy: 'revenue' })).toSorted()).toEqual(['assignee', 'orderBy', 'status'])
  expect(unknown(readEvents({ properties: [{ key: 'x', type: 'group' }] }))).toEqual(['properties'])
  expect(unknown(readExperiments({ status: 'exposure_frozen' }))).toEqual(['status'])
  expect(unknown(readLogs({ severityLevels: ['loud'] }))).toEqual(['severityLevels'])
  // Nothing is in it, so nothing is lost.
  expect(unknown(readIssues({ assignee: null, widgetFilters: null }))).toEqual([])
})

test('saved filters of recordings, ours and those of PostHog', () => {
  expect(readSavedFilter({ search: { from: '-1d', url: 'shop' } }).value.filters).toMatchObject({ from: '-1d', url: 'shop' })
  const event = { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }
  const inGroups = (values: unknown[], type = 'AND') => ({ type: 'AND', values: [{ type, values }] })
  const theirs = readSavedFilter({
    date_from: '-14d', date_to: null, order: 'start_time', filter_test_accounts: true,
    duration: [{ type: 'recording', key: 'active_seconds', operator: 'gt', value: 5 }],
    filter_group: inGroups([event, { type: 'events', id: 'paid', name: 'paid' }, { type: 'log_entry', key: 'message', operator: 'icontains', value: 'oops' }]),
  })
  expect(theirs.unknown).toEqual([])
  expect(theirs.value).toEqual({ filters: { from: '-14d', to: undefined, active: true, min: 5.001, events: ['paid'], console: 'oops' }, properties: [event], withoutTests: true })
  const others = readSavedFilter({
    filter_group: inGroups([event, { type: 'actions', id: 4 }, { type: 'recording', key: 'snapshot_source', value: 'web' }], 'OR'),
    duration: [{ key: 'inactive_seconds', operator: 'gt', value: 1 }],
  })
  expect(others.unknown.toSorted()).toEqual(['duration (inactive_seconds)', 'filter_group ($browser is Chrome or action 4 or recording snapshot_source)'])
  // Nothing of a choice is left, since the list would ask for that part always.
  expect(others.value.properties).toEqual([])
})

test('saved views of logs, ours and those of PostHog', () => {
  expect(readSavedView({ q: 'oops', levels: ['error'], services: ['web'], live: true })).toEqual({
    value: { dateRange: { date_from: '-1h', date_to: null }, searchTerm: 'oops', severityLevels: ['error'], serviceNames: ['web'] }, unknown: [],
  })
  const filter = { key: 'http.status', type: 'log_attribute', operator: 'exact', value: ['500'] }
  const theirs = readSavedView({ dateRange: { date_from: '-3h', date_to: null }, severityLevels: ['warn'], serviceNames: [], filterGroup: { type: 'AND', values: [{ type: 'AND', values: [filter] }] }, columns: ['x'] })
  expect(theirs.value).toMatchObject({ dateRange: { date_from: '-3h' }, severityLevels: ['warn'], filterGroup: [filter] })
  expect(theirs.unknown).toEqual(['columns'])
})
