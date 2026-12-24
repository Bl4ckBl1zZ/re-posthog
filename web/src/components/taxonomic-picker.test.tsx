import { screen, waitFor, within } from '@testing-library/react'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { watchSight } from '@/testing/in-sight'
import { createMockServer } from '@/testing/mock'
import { renderWithData } from '@/testing/render'

import { Button } from './button'
import { FilterBar } from './filter-bar'
import type { PropertyFilter } from './property-filter/filter'
import { filterOf, itemOf, type TaxonomicGroup, type TaxonomicItem, TaxonomicPicker } from './taxonomic-picker'

const GROUPS: TaxonomicGroup[] = ['events', 'event_properties', 'person_properties', 'sql']

const picker = (onPick: (item: TaxonomicItem) => void, groups = GROUPS, eventNames?: string[]) => (
  <TaxonomicPicker teamId={1} groups={groups} onPick={onPick} trigger={<Button>Choose</Button>} {...(eventNames && { eventNames })} />
)
const openIt = (user: ReturnType<typeof renderWithData>['user']) => user.click(screen.getByRole('button', { name: 'Choose' }))
const category = async (user: ReturnType<typeof renderWithData>['user'], name: string) => {
  await user.click(screen.getByRole('button', { name: /^Category: / }))
  await user.click(await screen.findByRole('menuitemradio', { name }))
}

test('searches all groups at once by the readable name, and Enter takes the first', async () => {
  const onPick = vi.fn()
  const { user } = renderWithData(picker(onPick))
  await openIt(user)
  await screen.findByRole('option', { name: 'Pageview' })
  expect(screen.getByRole('group', { name: 'Person properties' })).toBeTruthy()
  await user.keyboard('current url')
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(1))
  await user.keyboard('{Enter}')
  expect(onPick).toHaveBeenCalledWith(expect.objectContaining({ group: 'event_properties', name: '$current_url', value: '$current_url' }))
})

test('what was picked or pinned is on top the next time, and in a category of its own', async () => {
  const { user } = renderWithData(picker(() => undefined))
  await openIt(user)
  await user.click(await screen.findByRole('option', { name: 'order placed' }))
  await openIt(user)
  const recent = await screen.findByRole('group', { name: 'Recent' })
  expect(within(recent).getByRole('option', { name: 'order placed' })).toBeTruthy()

  await user.keyboard('pageleave')
  const card = await screen.findByRole('note', { name: 'About Pageleave' })
  expect(card.textContent).toContain('$pageleave')
  await user.click(within(card).getByRole('button', { name: 'Pin' }))
  await category(user, 'Pinned')
  await user.clear(screen.getByRole('combobox', { name: /^Search/ }))
  expect((await screen.findAllByRole('option')).map((option) => option.textContent)).toEqual(['Pageleave'])
})

test('properties that the event never had come only when asked for', async () => {
  const { user } = renderWithData(picker(() => undefined, ['event_properties'], ['$pageview']))
  await openIt(user)
  await screen.findByRole('option', { name: 'Browser' })
  expect(screen.queryByRole('option', { name: 'app_version' })).toBeNull()
  await user.click(screen.getByRole('option', { name: /never seen with this event/ }))
  expect(await screen.findByRole('option', { name: 'app_version' })).toBeTruthy()
})

test('takes an expression of SQL', async () => {
  const onPick = vi.fn()
  const { user } = renderWithData(picker(onPick))
  await openIt(user)
  await category(user, 'SQL expression')
  await user.type(await screen.findByRole('textbox', { name: 'SQL expression' }), 'amount > 10')
  await user.click(screen.getByRole('button', { name: 'Add SQL expression' }))
  expect(onPick).toHaveBeenCalledWith({ group: 'sql', name: 'amount > 10', value: 'amount > 10' })
})

test('loads more by scrolling', async () => {
  const sight = watchSight()
  const { world, user, rerender } = renderWithData(<div />)
  const names = Array.from({ length: 60 }, (_, index) => `event ${index}`)
  const server = createMockServer(world, [
    () => ({
      'GET /api/projects/:team/groups_types/': () => [],
      'GET /api/projects/:team/event_definitions/': ({ query }) => {
        const start = Number(query.get('offset') ?? 0)
        const results = names.slice(start, start + Number(query.get('limit'))).map((name) => ({ id: name, name }))
        return { count: names.length, next: start + results.length < names.length ? 'more' : null, previous: null, results }
      },
    }),
  ])
  vi.stubGlobal('fetch', (request: Request) => server(request))
  rerender(picker(() => undefined, ['events']))
  await openIt(user)
  await screen.findByRole('option', { name: 'event 49' })
  expect(screen.queryByRole('option', { name: 'event 50' })).toBeNull()
  sight.reach()
  expect(await screen.findByRole('option', { name: 'event 59' })).toBeTruthy()
})

test.each<PropertyFilter>([
  { type: 'event', key: '$browser', operator: 'exact' },
  { type: 'group', key: 'industry', operator: 'exact', group_type_index: 2 },
  { type: 'cohort', key: 'id', value: 11, operator: 'in', cohort_name: 'Paying customers' },
  { type: 'feature', key: '$feature/dark-mode', operator: 'exact' },
  { type: 'hogql', key: 'amount > 10' },
])('a filter of the type $type is made of the item that it gives', (filter) => {
  const item = itemOf(filter)
  expect(item && filterOf(item)).toEqual(filter)
})

test('events are no filters, and an address is a finished one', () => {
  expect(filterOf({ group: 'events', name: '$pageview', value: '$pageview' })).toBeNull()
  expect(filterOf({ group: 'page_urls', name: '/cart', value: '/cart' })).toEqual({ type: 'event', key: '$current_url', operator: 'exact', value: ['/cart'] })
})

function Bar({ onChange, start = [] }: { onChange: (filters: PropertyFilter[]) => void; start?: PropertyFilter[] }) {
  const [filters, setFilters] = useState(start)
  return (
    <FilterBar
      teamId={1}
      groups={['event_properties', 'person_properties', 'cohorts']}
      filters={filters}
      onChange={(next) => {
        setFilters(next)
        onChange(next)
      }}
    />
  )
}

test('a filter counts only when it has a value', async () => {
  const onChange = vi.fn()
  const { user } = renderWithData(<Bar onChange={onChange} />)
  await user.click(screen.getByRole('button', { name: 'Filter' }))
  await user.click(await screen.findByRole('option', { name: 'plan' }))
  const values = await screen.findByRole('combobox', { name: 'Values' })
  expect(onChange).not.toHaveBeenCalled()
  await user.type(values, 'team')
  await user.click(await screen.findByRole('option', { name: 'team' }))
  await user.click(screen.getByRole('button', { name: 'Done' }))
  expect(onChange.mock.calls).toEqual([[[{ type: 'person', key: 'plan', operator: 'exact', value: ['team'] }]]])
  expect(screen.getByRole('list', { name: 'Filters' })).toBeTruthy()
})

test.each([
  ['a question', (item: TaxonomicItem) => item.groupTypeIndex === undefined && item.name !== 'seats'],
  ['a list', ['plan', 'email']],
])('%s limits what can be picked, also when a chip changes', async (_, accept) => {
  const plan: PropertyFilter = { type: 'person', key: 'plan', operator: 'exact', value: ['team'] }
  const { user } = renderWithData(<FilterBar teamId={1} groups={['person_properties', 'group_properties']} filters={[plan]} onChange={() => undefined} accept={accept} />)
  await user.click(screen.getByRole('button', { name: 'Filter' }))
  await screen.findByRole('option', { name: 'plan' })
  expect(screen.queryByRole('option', { name: 'seats' })).toBeNull()
  expect(screen.queryByRole('option', { name: 'industry' })).toBeNull()
  await user.keyboard('{Escape}')
  await user.click(screen.getByRole('button', { name: /^plan/ }))
  await user.click(await screen.findByRole('combobox', { name: 'Property of person' }))
  await screen.findByRole('option', { name: 'plan' })
  expect(screen.queryByRole('option', { name: 'seats' })).toBeNull()
})

test('a filter without a value goes away again, and a chip is taken away by its cross', async () => {
  const onChange = vi.fn()
  const chrome: PropertyFilter = { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }
  const { user } = renderWithData(<Bar onChange={onChange} start={[chrome]} />)
  await user.click(screen.getByRole('button', { name: 'Filter' }))
  await user.click(await screen.findByRole('option', { name: 'plan' }))
  await screen.findByRole('combobox', { name: 'Values' })
  await user.click(screen.getByRole('button', { name: 'Done' }))
  expect(screen.getAllByRole('button', { name: /^Remove filter: / })).toHaveLength(1)
  expect(onChange).not.toHaveBeenCalled()
  await user.click(screen.getByRole('button', { name: /^Remove filter: Browser/ }))
  expect(onChange).toHaveBeenLastCalledWith([])
})
