import { createEvent, act, fireEvent, screen, within } from '@testing-library/react'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { renderWithData } from '@/testing/render'

import type { PropertyFilter } from '../property-filter/filter'
import { completeGroups, type FilterGroups, toGroups } from '../property-filter/groups'
import { FilterGroupsEditor } from '../property-filter/groups-editor'
import { type BreakdownFilter, breakdownsOf } from './breakdown'
import { BreakdownPicker } from './breakdown-picker'
import {
  completeSeries,
  type EventGroup,
  type EventsNode,
  isEventGroup,
  isSeriesComplete,
  mathOptions,
  seriesLetter,
  type SeriesNode,
  withMath,
} from './series'
import { SeriesEditor } from './series-editor'

const view: EventsNode = { kind: 'EventsNode', event: '$pageview' }
const chrome: PropertyFilter = { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }

/** Renders an editor that keeps its own value, and gives the last one. */
function edit<T>(start: T, render: (value: T, onChange: (value: T) => void) => React.ReactNode) {
  const last = { value: start }
  function Editor() {
    const [value, setValue] = useState(start)
    return render(value, (next) => {
      last.value = next
      setValue(next)
    })
  }
  return { ...renderWithData(<Editor />), last }
}
const editSeries = (series: SeriesNode[], props: Partial<Parameters<typeof SeriesEditor>[0]> = {}) =>
  edit(series, (value, onChange) => <SeriesEditor teamId={1} {...props} series={value} onChange={onChange} />)

async function pick(user: ReturnType<typeof renderWithData>['user'], box: string | RegExp, option: string | RegExp) {
  await user.click(screen.getByRole('combobox', { name: box }))
  await user.click(await screen.findByRole('option', { name: option }))
}

test('another event or action keeps the measure and the filters', async () => {
  const { user, last } = editSeries([{ ...view, math: 'dau', properties: [chrome] }])
  await pick(user, 'Event or action of A', 'Signed up')
  expect(last.value).toEqual([{ kind: 'ActionsNode', id: 32, name: 'Signed up', math: 'dau', properties: [chrome] }])
  await pick(user, 'Event or action of A', 'All events')
  expect(last.value).toEqual([{ kind: 'EventsNode', event: null, math: 'dau', properties: [chrome] }])
})

test('an event that was never seen can be written', async () => {
  const { user, last } = editSeries([view])
  await user.click(screen.getByRole('combobox', { name: 'Event or action of A' }))
  await user.keyboard('planned event')
  await user.click(await screen.findByRole('option', { name: /planned event/ }))
  expect(last.value).toEqual([{ kind: 'EventsNode', event: 'planned event' }])
})

test('the average asks for a number, and the sum keeps it', async () => {
  const { user, last } = editSeries([view])
  await pick(user, 'Count of A', 'Average')
  expect(last.value.every(isSeriesComplete)).toBe(false)
  await user.click(screen.getByRole('combobox', { name: 'Number for A' }))
  await screen.findByRole('option', { name: 'amount' })
  expect(screen.queryByRole('option', { name: 'Browser' })).toBeNull()
  await user.click(screen.getByRole('option', { name: 'amount' }))
  const property = { math_property: 'amount', math_property_type: 'numerical_event_properties' }
  expect(last.value).toEqual([{ ...view, math: 'avg', ...property }])
  await pick(user, 'Count of A', 'Sum')
  expect(last.value).toEqual([{ ...view, math: 'sum', ...property }])
  await pick(user, 'Count of A', 'Unique persons')
  expect(last.value).toEqual([{ ...view, math: 'dau' }])
})

test('numbers of a session can be measured', async () => {
  const { user, last } = editSeries([view])
  await pick(user, 'Count of A', 'Average')
  await pick(user, 'Number for A', 'Session duration')
  expect(last.value).toEqual([{ ...view, math: 'avg', math_property: '$session_duration', math_property_type: 'session_properties' }])
})

test('a page brings the filter for its address along, and another page takes its place', async () => {
  const { user, last } = editSeries([{ ...view, event: 'order placed', properties: [chrome] }])
  const pickPage = async (name: string) => {
    await user.click(screen.getByRole('combobox', { name: 'Event or action of A' }))
    await user.keyboard(name)
    await user.click(await screen.findByRole('option', { name: `https://shop.example.com/${name}` }))
  }
  const page = (name: string) => ({ type: 'event', key: '$current_url', operator: 'exact', value: [`https://shop.example.com/${name}`] })
  await pickPage('pricing')
  expect(last.value).toEqual([{ kind: 'EventsNode', event: '$pageview', properties: [chrome, page('pricing')] }])
  await pickPage('cart')
  expect(last.value).toEqual([{ kind: 'EventsNode', event: '$pageview', properties: [chrome, page('cart')] }])
})

test('a filter offers what the event of its row had, and the rest when asked', async () => {
  const { user } = editSeries([view])
  await user.click(screen.getByRole('button', { name: 'Filter A' }))
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await screen.findByRole('option', { name: 'Browser' })
  expect(screen.queryByRole('option', { name: 'app_version' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Category: All' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Event properties' }))
  await user.click(await screen.findByRole('option', { name: /never seen with this event/ }))
  expect(await screen.findByRole('option', { name: 'app_version' })).toBeTruthy()
})

test('rows are dragged to their new place', () => {
  const { last } = editSeries([view, { ...view, event: 'order placed' }])
  const [first, second] = screen.getAllByRole('listitem')
  const dataTransfer = { setData: () => undefined, setDragImage: () => undefined }
  fireEvent.dragStart(within(first as HTMLElement).getByTitle('Drag to change the order'), { dataTransfer })
  // Every box is empty here, so anything below 0 is past the middle. happy-dom leaves out where the mouse is.
  const over = createEvent.dragOver(second as HTMLElement, { dataTransfer })
  Object.defineProperty(over, 'clientY', { value: 10 })
  fireEvent(second as HTMLElement, over)
  expect(last.value.map((node) => (node as EventsNode).event)).toEqual(['order placed', '$pageview'])
})

test('unique groups go by the kinds of group of the project', async () => {
  const { user, last } = editSeries([view])
  await pick(user, 'Count of A', 'Unique companies')
  expect(last.value).toEqual([{ ...view, math: 'unique_group', math_group_type_index: 0 }])
})

test('rows are named, copied, moved and removed, down to the least number', async () => {
  const { user, last } = editSeries([view])
  const menu = async (mark: string, item: string) => {
    await user.click(screen.getByRole('button', { name: `More for ${mark}` }))
    await user.click(await screen.findByRole('menuitem', { name: item }))
  }
  await user.click(screen.getByRole('button', { name: 'More for A' }))
  expect(await screen.findByRole('menuitem', { name: 'Rename' })).toBeTruthy()
  expect(screen.queryByRole('menuitem', { name: 'Remove' })).toBeNull()
  await user.click(screen.getByRole('menuitem', { name: 'Rename' }))
  await user.type(await screen.findByRole('textbox', { name: 'Name of A' }), 'Views')
  await menu('A', 'Duplicate')
  await pick(user, 'Event or action of B', 'order placed')
  expect(last.value).toEqual([
    { ...view, custom_name: 'Views' },
    { kind: 'EventsNode', event: 'order placed', custom_name: 'Views' },
  ])
  await menu('B', 'Move up')
  expect(last.value.map((node) => (node as EventsNode).event)).toEqual(['order placed', '$pageview'])
  await menu('A', 'Remove')
  expect(last.value).toEqual([{ ...view, custom_name: 'Views' }])
})

test('open filters move with their row', async () => {
  const { user } = editSeries([view, { ...view, event: 'order placed' }])
  await user.click(screen.getByRole('button', { name: 'Filter A' }))
  await user.click(screen.getByRole('button', { name: 'More for A' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Move down' }))
  const [first, second] = screen.getAllByRole('listitem')
  expect(within(first as HTMLElement).queryByRole('button', { name: 'Add filter' })).toBeNull()
  expect(within(second as HTMLElement).getByRole('button', { name: 'Add filter' })).toBeTruthy()
})

test('kinds that cannot be edited are shown and kept', async () => {
  const other: SeriesNode = { kind: 'DataWarehouseNode', name: 'orders', table_name: 'orders', id_field: 'id' }
  const { user, last } = editSeries([other])
  expect(screen.getByText('orders')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Add series' }))
  await user.click(await screen.findByRole('option', { name: 'Pageview' }))
  expect(last.value).toEqual([other, view])
})

test('names of events are those of this project', async () => {
  const { user } = editSeries([{ kind: 'EventsNode', event: null }], { teamId: 7 })
  await user.click(screen.getByRole('combobox', { name: 'Event or action of A' }))
  expect(await screen.findByRole('option', { name: 'only in 7' })).toBeTruthy()
  expect(screen.queryByRole('option', { name: 'Pageview' })).toBeNull()
})

test('letters go on after Z, and only finished parts are sent', () => {
  expect([0, 25, 26, 27, 52].map(seriesLetter)).toEqual(['A', 'Z', 'AA', 'AB', 'BA'])
  expect(completeSeries([{ ...view, properties: [chrome, { ...chrome, value: [] }] }])).toEqual([
    { ...view, properties: [chrome] },
  ])
  expect(isSeriesComplete(withMath(view, 'hogql'))).toBe(false)
  expect(isSeriesComplete({ ...view, math: 'hogql', math_hogql: 'count()' })).toBe(true)
  expect(mathOptions('stickiness', [])[0]?.value).toBe('dau')
})

const editBreakdown = (value: BreakdownFilter, max: 1 | 3 = 3) =>
  edit(value, (current, onChange) => <BreakdownPicker teamId={1} max={max} value={current} onChange={onChange} />)

test('up to three breakdowns, in the form that trends use', async () => {
  const { user, last } = editBreakdown({})
  for (const name of ['Browser', 'plan', 'industry']) {
    await user.click(screen.getByRole('button', { name: 'Add breakdown' }))
    await user.click(await screen.findByRole('option', { name }))
  }
  expect(last.value).toEqual({
    breakdowns: [
      { property: '$browser', type: 'event' },
      { property: 'plan', type: 'person' },
      { property: 'industry', type: 'group', group_type_index: 0 },
    ],
  })
  expect(screen.queryByRole('button', { name: 'Add breakdown' })).toBeNull()
  const limit = screen.getByRole('textbox', { name: /Show at most/ })
  await user.clear(limit)
  await user.type(limit, '7')
  expect(last.value.breakdown_limit).toBe(7)
  await user.click(screen.getByRole('button', { name: 'Remove breakdown by plan' }))
  expect(last.value.breakdowns).toHaveLength(2)
  expect(last.value.breakdown_limit).toBe(7)
})

test('a funnel gets the form with one breakdown', async () => {
  const { user, last } = editBreakdown({}, 1)
  await user.click(screen.getByRole('button', { name: 'Add breakdown' }))
  await user.click(await screen.findByRole('option', { name: 'industry' }))
  expect(last.value).toEqual({ breakdown: 'industry', breakdown_type: 'group', breakdown_group_type_index: 0 })
  expect(screen.queryByRole('button', { name: 'Add breakdown' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Remove breakdown by industry' }))
  expect(last.value).toEqual({})
})

test('cohorts stand alone and can be several', async () => {
  const { user, last } = editBreakdown({ breakdown: ['all'], breakdown_type: 'cohort' })
  expect(screen.getByText('Everyone')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Add cohort' }))
  await screen.findByRole('option', { name: 'Paying customers' })
  expect(screen.queryByRole('option', { name: 'Browser' })).toBeNull()
  await user.click(screen.getByRole('option', { name: 'Paying customers' }))
  expect(last.value).toEqual({ breakdown: ['all', 11], breakdown_type: 'cohort' })
})

test('the older form keeps its settings when it is read', () => {
  expect(
    breakdownsOf({ breakdown: '$current_url', breakdown_normalize_url: true, breakdown_histogram_bin_count: 4 }),
  ).toEqual([{ property: '$current_url', type: 'event', histogram_bin_count: 4, normalize_url: true }])
})

test('groups of filters are joined with and or or', async () => {
  const nested = { type: 'AND' as const, values: [chrome] }
  const start: FilterGroups = { type: 'AND', values: [{ type: 'AND', values: [chrome, nested] }] }
  const { user, last } = edit(start, (groups, onChange) => (
    <FilterGroupsEditor teamId={1} groups={groups} onChange={onChange} />
  ))
  await pick(user, 'Match which conditions of group 1', 'any')
  // Another filter in a group leaves the group inside of it alone.
  const first = screen.getByRole('group', { name: 'Filter group 1' })
  await user.click(within(first).getByRole('button', { name: 'Add filter' }))
  await user.click(await screen.findByRole('option', { name: 'plan' }))
  expect(last.value.values[0]?.values).toEqual([chrome, { type: 'person', key: 'plan', operator: 'exact' }, nested])
  await user.click(within(first).getByRole('button', { name: 'Remove filter 2' }))
  await user.click(screen.getByRole('button', { name: 'Add filter group' }))
  await pick(user, 'Match which groups', 'any')
  const second = screen.getByRole('group', { name: 'Filter group 2' })
  await user.click(within(second).getByRole('button', { name: 'Add filter' }))
  await user.click(await screen.findByRole('option', { name: 'seats' }))
  expect(last.value).toEqual({
    type: 'OR',
    values: [
      { type: 'OR', values: [chrome, nested] },
      { type: 'AND', values: [{ type: 'person', key: 'seats', operator: 'exact' }] },
    ],
  })
  // The second has no value yet, so there is nothing to send of it.
  expect(completeGroups(last.value)).toEqual({ type: 'OR', values: [{ type: 'OR', values: [chrome, nested] }] })
  await act(() => user.click(screen.getByRole('button', { name: 'Remove group 1' })))
  expect(completeGroups(last.value)).toBeUndefined()
})

test('older lists of filters become one group', () => {
  expect(toGroups([chrome])).toEqual({ type: 'AND', values: [{ type: 'AND', values: [chrome] }] })
  expect(toGroups([]).values).toEqual([])
  expect(toGroups(undefined).values).toEqual([])
})

test('changing a breakdown keeps settings that this app does not show', async () => {
  const { user, last } = editBreakdown({ breakdowns: [{ property: 'a', type: 'event' }], breakdown_path_cleaning: true })
  await user.click(screen.getByRole('button', { name: 'Add breakdown' }))
  await user.click(await screen.findByRole('option', { name: 'plan' }))
  expect(last.value.breakdowns).toHaveLength(2)
  expect(last.value.breakdown_path_cleaning).toBe(true)
})

test.each<[BreakdownFilter, BreakdownFilter]>([
  [{ breakdown: ['a', 'b', 'c'], breakdown_type: 'event' }, { breakdown: ['a', 'c'], breakdown_type: 'event' }],
  [
    { breakdowns: [{ property: 'a', type: 'event' }, { property: 'b', type: 'event' }, { property: 'c', type: 'person' }] },
    { breakdowns: [{ property: 'a', type: 'event' }, { property: 'c', type: 'person' }] },
  ],
])('a stored funnel keeps its other breakdowns: %j', async (stored, expected) => {
  const { user, last } = editBreakdown(stored, 1)
  await user.click(screen.getByRole('button', { name: 'Remove breakdown by b' }))
  expect(last.value).toEqual(expected)
})

test('a row that comes back from outside gets a key of its own', async () => {
  const errors = vi.spyOn(console, 'error')
  const start: SeriesNode[] = ['a', 'b', 'c'].map((event) => ({ kind: 'EventsNode', event }))
  const { user, rerender } = renderWithData(<SeriesEditor teamId={1} series={start} onChange={() => undefined} />)
  await user.click(screen.getByRole('button', { name: 'More for A' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Remove' }))
  rerender(<SeriesEditor teamId={1} series={[...start]} onChange={() => undefined} />)
  expect(screen.getAllByRole('listitem')).toHaveLength(3)
  expect(errors.mock.calls.filter(([text]) => String(text).includes('same key'))).toEqual([])
})

test('a name of null is no name', () => {
  editSeries([{ ...view, custom_name: null }])
  expect(screen.queryByRole('textbox', { name: 'Name of A' })).toBeNull()
})

test('other stored forms of filter groups work too', () => {
  expect(toGroups({})).toEqual({ type: 'AND', values: [] })
  const group: FilterGroups['values'][number] = { type: 'AND', values: [chrome] }
  const groups = toGroups({ type: 'OR', values: [chrome, group] })
  expect(groups).toEqual({ type: 'OR', values: [{ type: 'OR', values: [chrome] }, group] })
  expect(completeGroups(groups)).toEqual(groups)
})

test('several events are one series, with one measure and filters of their own', async () => {
  const { user, last } = editSeries([{ ...view, math: 'dau', properties: [chrome] }], { canCombine: true })
  await user.click(screen.getByRole('button', { name: 'More for A' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Combine with another event' }))
  // "All events" with another one would be all events.
  expect(await screen.findByRole('option', { name: 'Signed up' })).toBeTruthy()
  expect(screen.queryByRole('option', { name: 'All events' })).toBeNull()
  await user.click(screen.getByRole('option', { name: 'Signed up' }))
  const both = [
    { ...view, math: 'dau', properties: [chrome] },
    { kind: 'ActionsNode', id: 32, name: 'Signed up', math: 'dau' },
  ]
  expect(last.value).toEqual([{ kind: 'GroupNode', operator: 'OR', name: '$pageview, Signed up', math: 'dau', nodes: both }])

  await pick(user, 'Count of A', 'Total count')
  expect(last.value).toEqual([
    {
      kind: 'GroupNode',
      operator: 'OR',
      name: '$pageview, Signed up',
      nodes: [{ ...view, properties: [chrome] }, { kind: 'ActionsNode', id: 32, name: 'Signed up' }],
    },
  ])
  await user.click(screen.getByRole('button', { name: 'Or another event' }))
  await user.click(await screen.findByRole('option', { name: 'Pageleave' }))
  expect((last.value[0] as EventGroup).nodes).toHaveLength(3)
  await user.click(screen.getByRole('button', { name: 'Remove event 1 of A' }))
  await user.click(screen.getByRole('button', { name: 'Remove event 1 of A' }))
  expect(last.value).toEqual([{ kind: 'EventsNode', event: '$pageleave' }])
})

test('a copied series of several events keeps what this app does not know', () => {
  const stored = {
    kind: 'GroupNode', operator: 'OR', version: 2, custom_name: 'Signs of life', math: 'sum', math_property: 'amount',
    nodes: [view, { ...view, event: '$pageleave', version: 1 }],
  } as unknown as EventGroup
  expect(isEventGroup(stored)).toBe(true)
  expect(withMath(stored, 'avg')).toEqual({
    ...stored, math: 'avg',
    nodes: [{ ...view, math: 'avg' }, { ...view, event: '$pageleave', version: 1, math: 'avg' }],
  })
  expect(isEventGroup({ ...stored, operator: 'AND' })).toBe(false)
  expect(isEventGroup({ ...stored, nodes: [{ kind: 'DataWarehouseNode' }] })).toBe(false)
  const unfinished = { ...stored, nodes: [{ ...view, properties: [chrome, { type: 'event', key: 'a', operator: 'exact', value: [] }] }] }
  expect(completeSeries([unfinished as SeriesNode])).toEqual([{ ...stored, nodes: [{ ...view, properties: [chrome] }] }])
})

