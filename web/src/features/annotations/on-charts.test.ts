import { expect, test } from 'vitest'

import type { QueryNode } from '@/api/query'

import type { Annotation } from './api'
import { notesFor } from './on-charts'

const note = (id: number, more: Partial<Annotation> = {}): Annotation => ({
  id,
  content: `note ${id}`,
  date_marker: '2026-12-10T09:30:15Z',
  scope: 'project',
  dashboard_item: null,
  insight_short_id: null,
  insight_name: null,
  dashboard_id: null,
  dashboard_name: null,
  emoji: null,
  hidden_in_user_interface: false,
  created_by: null,
  created_at: '2026-12-10T10:00:00Z',
  ...more,
})
const notes = [
  note(1),
  note(2, { scope: 'organization', emoji: '🚀' }),
  note(3, { scope: 'dashboard_item', dashboard_item: 7 }),
  note(4, { scope: 'dashboard_item', dashboard_item: 8 }),
  note(5, { scope: 'dashboard', dashboard_id: 70 }),
  note(6, { scope: 'dashboard', dashboard_id: 80 }),
  note(7, { hidden_in_user_interface: true }),
]
const trends = (trendsFilter: object = {}): QueryNode => ({ kind: 'InsightVizNode', source: { kind: 'TrendsQuery', series: [], trendsFilter } })
const funnel = (funnelsFilter: object): QueryNode => ({ kind: 'FunnelsQuery', series: [], funnelsFilter })
const ids = (query: QueryNode, insight: number | null = 7, dashboards: number[] = [70]) => notesFor(notes, query, { insight, dashboards }).map(({ id }) => id)

test('a chart has the notes of its insight, its dashboards, the project and the organisation', () => {
  expect(ids(trends())).toEqual([1, 2, 3, 5])
  expect(ids(trends(), 8, [80])).toEqual([1, 2, 4, 6])
  expect(ids(trends(), null, [])).toEqual([1, 2])
  expect(notesFor(notes, trends(), { insight: null, dashboards: [] })[1]).toEqual({ id: 2, date: '2026-12-10T09:30:15Z', content: '🚀 note 2' })
})

test('the insight says which ones, and charts without time have none', () => {
  expect(ids(trends({ annotationsScope: 'dashboard' }))).toEqual([5])
  expect(ids(trends({ showAnnotations: false }))).toEqual([])
  expect(ids(trends({ display: 'ActionsPie' }))).toEqual([])
  expect(ids(funnel({ funnelVizType: 'trends', annotationsScope: 'organization' }))).toEqual([2])
  expect(ids(funnel({ funnelVizType: 'steps' }))).toEqual([])
  expect(ids({ kind: 'HogQLQuery', query: 'SELECT 1' })).toEqual([])
  // Charts of SQL only have them if somebody turned them on.
  const sql = (chartSettings: object): QueryNode => ({ kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: 'SELECT 1' }, chartSettings })
  expect(ids(sql({}))).toEqual([])
  expect(ids(sql({ showAnnotations: true }))).toEqual([1, 2, 3, 5])
  expect(ids(sql({ showAnnotations: true, annotationsScope: 'dashboard' }))).toEqual([5])
})
