import { screen, within } from '@testing-library/react'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { renderWithData } from '@/testing/render'

import { describeFilter, type FilterType, INSIGHT_TYPES, isComplete, type PropertyFilter, PropertyFilterEditor } from '.'
import { withOperator } from './filter'
import { OPERATORS, operatorsFor } from './operators'

const onChange = vi.fn<(filters: PropertyFilter[]) => void>()

function Editor({ start, types }: { start: PropertyFilter[]; types?: readonly FilterType[] }) {
  const [filters, setFilters] = useState(start)
  return (
    <PropertyFilterEditor
      teamId={1}
      filters={filters}
      {...(types && { types })}
      onChange={(next) => {
        onChange(next)
        setFilters(next)
      }}
    />
  )
}

const last = () => onChange.mock.lastCall?.[0]

test('adds an event filter with values from a list and free text', async () => {
  const { user } = renderWithData(<Editor start={[]} />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await user.click(await screen.findByRole('option', { name: 'Browser' }))
  expect(last()).toEqual([{ type: 'event', key: '$browser', operator: 'exact' }])
  const values = screen.getByRole('combobox', { name: 'Values' })
  await user.click(values)
  await user.click(await screen.findByRole('option', { name: 'Firefox' }))
  await user.type(values, 'Netscape')
  await user.click(await screen.findByRole('option', { name: /Netscape/ }))
  expect(last()?.[0]?.value).toEqual(['Firefox', 'Netscape'])
})

test('offers persons, groups and cohorts, and finds them by name', async () => {
  const { user } = renderWithData(<Editor start={[]} />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await screen.findByRole('option', { name: 'industry' })
  for (const group of ['Event properties', 'Person properties', 'Company properties', 'Cohorts']) {
    expect(screen.getByRole('group', { name: group })).toBeTruthy()
  }
  await user.keyboard('paying')
  await user.click(await screen.findByRole('option', { name: 'Paying customers' }))
  expect(last()).toEqual([
    { type: 'cohort', key: 'id', value: 11, operator: 'in', cohort_name: 'Paying customers' },
  ])
})

test('offers the operators that fit the type, and starts the value again', async () => {
  const start: PropertyFilter[] = [{ type: 'event', key: 'amount', operator: 'gt', value: 5 }]
  const { user } = renderWithData(<Editor start={start} />)
  await vi.waitFor(async () => {
    await user.click(screen.getByRole('combobox', { name: 'Condition' }))
    expect(screen.getByRole('option', { name: 'is between' })).toBeTruthy()
    expect(screen.queryByRole('option', { name: 'starts with' })).toBeNull()
  })
  await user.click(screen.getByRole('option', { name: 'is between' }))
  expect(last()).toEqual([{ type: 'event', key: 'amount', operator: 'between' }])
  await user.type(screen.getByRole('textbox', { name: 'From' }), '1.5')
  await user.type(screen.getByRole('textbox', { name: 'To' }), '10')
  expect(last()?.[0]?.value).toEqual([1.5, 10])
})

test('feature flags can depend on flags, but not on events', async () => {
  const { user } = renderWithData(<Editor start={[]} types={['person', 'flag']} />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await user.click(await screen.findByRole('option', { name: 'dark-mode' }))
  expect(last()).toMatchObject([{ type: 'flag', key: '22', operator: 'flag_evaluates_to', value: true }])
  await user.click(screen.getByRole('combobox', { name: 'Property of flag' }))
  expect(screen.queryByRole('group', { name: 'Event properties' })).toBeNull()
})

test('typing asks the server once, not for every letter', async () => {
  const { user, world } = renderWithData(<Editor start={[]} />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await screen.findByRole('option', { name: 'industry' })
  world.requests = []
  await user.keyboard('current')
  await screen.findByRole('option', { name: 'Current URL' })
  await new Promise((resolve) => setTimeout(resolve, 600))
  // One for each kind: event, person, company and cohort.
  expect(world.requests).toHaveLength(4)
})

test('another project has its own properties', async () => {
  const { user, rerender } = renderWithData(<PropertyFilterEditor teamId={1} filters={[]} onChange={onChange} />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await screen.findByRole('option', { name: 'Browser' })
  await user.keyboard('{Escape}')
  rerender(<PropertyFilterEditor teamId={7} filters={[]} onChange={onChange} key="7" />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await screen.findByRole('option', { name: 'only_in_7' })
  expect(screen.queryByRole('option', { name: 'Browser' })).toBeNull()
})

test('a filter says whose property it uses', () => {
  const start: PropertyFilter[] = [
    { type: 'event', key: 'plan', operator: 'is_set' },
    { type: 'person', key: 'plan', operator: 'is_set' },
  ]
  renderWithData(<Editor start={start} />)
  const [event, person] = screen.getAllByRole('combobox', { name: /^Property/ })
  expect(event?.textContent).toMatch(/event/i)
  expect(person?.textContent).toMatch(/person/i)
})

test('keeps filters it cannot edit, and can remove them', async () => {
  const start: PropertyFilter[] = [
    { type: 'hogql', key: 'properties.a > 1' },
    { type: 'person', key: 'email', operator: 'is_set' },
  ]
  const { user } = renderWithData(<Editor start={start} />)
  const [first] = screen.getAllByRole('listitem')
  expect(within(first!).getByText('properties.a > 1')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Remove filter 1' }))
  expect(last()).toEqual([start[1]])
})

test('knows which filters are finished', () => {
  expect(isComplete({ type: 'event', key: 'a', operator: 'exact' })).toBe(false)
  expect(isComplete({ type: 'event', key: 'a', operator: 'exact', value: [] })).toBe(false)
  expect(isComplete({ type: 'event', key: 'a', operator: 'exact', value: ['x'] })).toBe(true)
  expect(isComplete({ type: 'event', key: 'a', operator: 'is_set' })).toBe(true)
  expect(isComplete({ type: 'event', key: 'a', operator: 'between', value: [1, ''] })).toBe(false)
  expect(isComplete({ type: 'event', key: 'a', operator: 'gt', value: 0 })).toBe(true)
})

test('keeps the value where the new operator takes the same kind', () => {
  const filter = { type: 'event', key: 'a', operator: 'exact', value: ['x'] } as const
  expect(withOperator({ ...filter, value: ['x'] }, 'is_not')).toMatchObject({ value: ['x'] })
  expect(withOperator({ ...filter, value: ['x'] }, 'icontains')).toMatchObject({ value: 'x' })
  expect(withOperator({ ...filter, value: ['x', 'y'] }, 'icontains')).not.toHaveProperty('value')
  expect(withOperator({ ...filter, value: ['x'] }, 'is_set')).not.toHaveProperty('value')
})

test('describes filters in words', () => {
  expect(describeFilter({ type: 'event', key: 'a', operator: 'exact', value: ['x', 'y'] })).toBe('a is x or y')
  expect(describeFilter({ type: 'cohort', key: 'id', value: 3, operator: 'not_in' })).toBe('person is not in cohort 3')
})

test('every operator can be reached', () => {
  const kinds = ['String', 'Numeric', 'Boolean', 'DateTime', 'Duration'] as const
  const reachable = new Set<string>([
    ...kinds.flatMap((kind) => operatorsFor(kind, 'x')),
    ...operatorsFor('String', '$pathname'),
    // Set by picking a cohort or a flag.
    ...['in', 'not_in', 'flag_evaluates_to'],
  ])
  expect(Object.keys(OPERATORS).filter((name) => !reachable.has(name))).toEqual([])
})

test('"is empty" is a condition that counts, and is shown', () => {
  const empty: PropertyFilter = { type: 'event', key: 'plan', operator: 'exact', value: '' }
  expect(isComplete(empty)).toBe(true)
  expect(isComplete({ ...empty, operator: 'icontains' })).toBe(false)
  renderWithData(<Editor start={[empty]} />)
  expect(screen.getByText('(empty)')).toBeTruthy()
})

test('filters without an operator, or with an unknown one, do not break the editor', () => {
  const broken = [
    { type: 'event', key: 'plan', value: ['a'] },
    { type: 'event', key: 'plan', operator: 'from_the_future', value: 'x' },
  ] as unknown as PropertyFilter[]
  renderWithData(<Editor start={broken} />)
  expect(broken.map(isComplete)).toEqual([true, true])
  expect(screen.getByRole('combobox', { name: 'Condition' }).textContent).toBe('is')
  expect(screen.getByText('plan from_the_future x')).toBeTruthy()
})

test('another value leaves numbers and booleans in the list as they are', async () => {
  const { user } = renderWithData(<Editor start={[{ type: 'event', key: '$os', operator: 'exact', value: [1, true] }]} />)
  await user.click(screen.getByRole('combobox', { name: 'Values' }))
  await user.click(await screen.findByRole('option', { name: 'Linux' }))
  expect(last()?.[0]?.value).toEqual([1, true, 'Linux'])
})

test('"contains" with several texts shows them', () => {
  renderWithData(<Editor start={[{ type: 'event', key: '$os', operator: 'icontains', value: ['Win', 'Lin'] }]} />)
  expect(screen.getByText('Win')).toBeTruthy()
  expect(screen.getByText('Lin')).toBeTruthy()
})

test('the next date filter moves up with its own kind of date', async () => {
  const at = { type: 'event', key: 'ordered_at', operator: 'is_date_after' } as const
  const { user } = renderWithData(<Editor start={[{ ...at, value: '-7d' }, { ...at, value: '2026-12-01' }]} />)
  await user.click(screen.getByRole('button', { name: 'Remove filter 1' }))
  expect((screen.getByLabelText<HTMLInputElement>('Date')).value).toBe('2026-12-01')
})

test('Escape closes the list and keeps the values, also when it is closed already', async () => {
  const { user } = renderWithData(<Editor start={[{ type: 'event', key: '$browser', operator: 'exact', value: ['Firefox'] }]} />)
  await user.click(screen.getByRole('combobox', { name: 'Values' }))
  await screen.findByRole('option', { name: 'Firefox' })
  onChange.mockClear()
  await user.keyboard('{Escape}{Escape}{Escape}')
  expect(onChange).not.toHaveBeenCalled()
  expect(screen.getByRole('button', { name: 'Remove Firefox' })).toBeTruthy()
})

test('the list of values can be asked for again, and stays open', async () => {
  const { user, world } = renderWithData(<Editor start={[{ type: 'event', key: '$browser', operator: 'exact' }]} />)
  await user.click(screen.getByRole('combobox', { name: 'Values' }))
  await screen.findByRole('option', { name: 'Firefox' })
  const asked = () => world.requests.filter(({ path }) => path.endsWith('/events/values/')).length
  const before = asked()
  await user.click(screen.getByRole('button', { name: 'Refresh values' }))
  await vi.waitFor(() => expect(asked()).toBe(before + 1))
  expect(await screen.findByRole('option', { name: 'Firefox' })).toBeTruthy()
})

test('filters of insights take the address of a page or an email address at once', async () => {
  const { user } = renderWithData(<Editor start={[]} types={INSIGHT_TYPES} />)
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await user.keyboard('pricing')
  await user.click(await screen.findByRole('option', { name: 'https://shop.example.com/pricing' }))
  expect(last()).toEqual([{ type: 'event', key: '$current_url', operator: 'exact', value: ['https://shop.example.com/pricing'] }])
  await user.click(screen.getByRole('button', { name: 'Add filter' }))
  await user.keyboard('ada@')
  await user.click(await screen.findByRole('option', { name: 'ada@example.com' }))
  expect(last()?.[1]).toEqual({ type: 'person', key: 'email', operator: 'exact', value: ['ada@example.com'] })
})
