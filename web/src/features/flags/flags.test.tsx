import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import type { FeatureFlag } from './api'
import { flags } from './mock'
import { evenShares, findProblems, newForm, toChange, toForm } from './model'
import { flagSnippets } from './snippets'
import { toSeries } from './usage'

const LIST = '/project/1/feature_flags'
const API = '/api/projects/1/feature_flags/'

test('finds a flag and turns it off after asking', async () => {
  const { user, world } = renderApp(LIST)
  await user.type(await screen.findByLabelText('Search flags'), 'checkout')
  await waitFor(() => expect(screen.queryByText('dark-mode')).toBeNull())
  await user.click(await screen.findByRole('switch', { name: /^On.*new-checkout/ }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Turn off new-checkout?' })
  expect(sent(world, 'PATCH', `${API}21/`)).toEqual([])
  await user.click(within(dialog).getByRole('button', { name: 'Turn off' }))
  expect(await screen.findByRole('switch', { name: /^Off.*new-checkout/ })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}21/`)).toEqual([{ active: false }])
})

test('the filters of the list are in the address', async () => {
  const { world } = renderApp(`${LIST}?state=stale&type=boolean`)
  expect(await screen.findByText('dark-mode')).toBeTruthy()
  const query = world.requests.find(({ path }) => path === API)?.query
  expect(query).toContain('active=STALE')
  expect(query).toContain('type=boolean')
})

test('makes a flag, and shows a taken key at its field', async () => {
  const { user, world, router } = renderApp(`${LIST}/new`)
  await user.click(await screen.findByRole('button', { name: 'Create flag' }))
  expect(await screen.findByText('A flag needs a key.')).toBeTruthy()
  const key = screen.getByLabelText('Key')
  await user.type(key, 'dark-mode')
  await user.click(screen.getByRole('button', { name: 'Create flag' }))
  expect(await screen.findByText('There is already a feature flag with this key.')).toBeTruthy()
  await user.clear(key)
  await user.type(key, 'fast search')
  const share = screen.getByLabelText('Release to')
  await user.clear(share)
  await user.type(share, '25')
  await user.click(screen.getByRole('button', { name: 'Create flag' }))
  await waitFor(() => expect(router.state.location.pathname).toMatch(/feature_flags\/\d+$/))
  expect(sent(world, 'POST', API).at(-1)).toMatchObject({
    key: 'fast-search',
    active: true,
    filters: { groups: [{ properties: [], rollout_percentage: 25, variant: null }], multivariate: null },
  })
})

test('an edit sends only what changed, with the version that was edited', async () => {
  const { user, world } = renderApp(`${LIST}/21/edit`)
  await user.type(await screen.findByLabelText('Description', { selector: 'textarea' }), '!')
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByRole('tab', { name: 'Overview' })
  const [body] = sent(world, 'PATCH', `${API}21/`)
  expect(Object.keys(body ?? {}).toSorted()).toEqual(['name', 'original_flag', 'version'])
  expect(body).toMatchObject({ name: 'Checkout on one page!', version: 4 })
})

test('a flag that cannot be read can be turned off or replaced', async () => {
  const { user, world } = renderApp(`${LIST}/26/edit`)
  expect(await screen.findByText(/cannot be read/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  expect(await screen.findByRole('tab', { name: 'Overview' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}26/`)[0]).toMatchObject({ filters: { groups: [{ rollout_percentage: 0 }] } })
})

test('shows usage, the test, code and history', async () => {
  const { user } = renderApp(`${LIST}/21`)
  await user.click(await screen.findByRole('tab', { name: 'Usage' }))
  expect(await screen.findByRole('cell', { name: 'short' })).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Test' }))
  await user.type(await screen.findByLabelText('Distinct ID'), 'kim')
  await user.click(screen.getByRole('button', { name: 'Test' }))
  expect(await screen.findByText(/Matched condition set 1/)).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Code' }))
  expect((await screen.findByRole('region', { name: 'JavaScript code' })).textContent).toContain('new-checkout')
  await user.click(screen.getByRole('tab', { name: 'History' }))
  expect(await screen.findByText('Created the flag')).toBeTruthy()
  expect(screen.getByText('By schedule')).toBeTruthy()
})

test('schedules a change and removes it', async () => {
  const { user, world } = renderApp(`${LIST}/22?tab=schedule`)
  await user.click(await screen.findByRole('button', { name: 'Schedule a change' }))
  await user.click(await screen.findByRole('button', { name: 'Schedule' }))
  await user.click(await screen.findByRole('button', { name: 'Remove: Turn off' }))
  expect(flags(world).schedule.at(-1)).toMatchObject({
    record_id: '22',
    model_name: 'FeatureFlag',
    payload: { operation: 'update_status', value: false },
  })
  await user.click(await screen.findByRole('button', { name: 'Remove' }))
  expect(await screen.findByText('Nothing scheduled')).toBeTruthy()
})

test('repeats a change, pauses it and goes on', async () => {
  const { user, world } = renderApp(`${LIST}/22?tab=schedule`)
  await user.click(await screen.findByRole('button', { name: 'Schedule a change' }))
  await user.click(await screen.findByRole('combobox', { name: 'Repeat' }))
  await user.click(await screen.findByRole('option', { name: /Cron/ }))
  await user.click(screen.getByRole('button', { name: 'Schedule' }))
  expect(await screen.findByText(/five fields/i)).toBeTruthy()
  await user.type(screen.getByLabelText(/Cron expression/), '0 9 * * 1-5')
  await user.click(screen.getByRole('button', { name: 'Schedule' }))
  await user.click(await screen.findByRole('button', { name: 'Pause: Turn off' }))
  expect(await screen.findByText('Paused')).toBeTruthy()
  expect(flags(world).schedule.at(-1)).toMatchObject({ is_recurring: false, cron_expression: '0 9 * * 1-5' })
  await user.click(await screen.findByRole('button', { name: 'Resume: Turn off' }))
  expect(await screen.findByRole('button', { name: 'Pause: Turn off' })).toBeTruthy()
  expect(flags(world).schedule.at(-1)).toMatchObject({ is_recurring: true })
})

test('makes an early access feature and moves it to another stage', async () => {
  const { user, world } = renderApp('/project/1/early_access_features')
  await user.click(await screen.findByRole('button', { name: 'New feature' }))
  await user.type(await screen.findByLabelText('Name'), 'Dark mode')
  await user.click(screen.getByRole('button', { name: 'Create feature' }))
  expect(await screen.findByText(/already exists/)).toBeTruthy()
  await user.type(screen.getByLabelText('Name'), ' 2')
  await user.click(screen.getByRole('button', { name: 'Create feature' }))
  await user.click(await screen.findByRole('link', { name: 'Dark mode 2' }))
  const panel = await screen.findByRole('dialog', { name: 'Dark mode 2' })
  await user.click(within(panel).getByRole('combobox', { name: 'Stage' }))
  await user.click(await screen.findByRole('option', { name: /Beta/ }))
  await user.click(within(panel).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(flags(world).early[0]?.stage).toBe('beta'))
})

test('says when somebody may not see flags', async () => {
  renderApp(LIST, (world) => {
    world.intercept = ({ path }) =>
      path === API ? fail(403, 'permission_denied', 'You do not have access.') : undefined
  })
  expect(await screen.findByText('You do not have access.')).toBeTruthy()
})

const stored = (change: Partial<FeatureFlag>) =>
  ({ filters: {}, tags: [], version: 2, broken: false, features: [], experiment_set_metadata: [], ...change }) as unknown as FeatureFlag

test('keeps what the form does not know, such as old super groups, which have no effect', () => {
  const condition = { properties: [], rollout_percentage: 10, variant: null, sort_key: 'a' }
  const flag = stored({
    key: 'a',
    filters: { groups: [condition], super_groups: [condition], payloads: {} },
    is_remote_configuration: false,
  })
  const form = toForm(flag)
  expect(form.enrollment).toBe(false)
  const change = toChange({ ...form, conditions: [{ ...condition, rollout_percentage: 20 }] }, flag)
  expect(change.filters).toEqual({ groups: [{ ...condition, rollout_percentage: 20 }] })
})

test('finds what is wrong before it is sent', () => {
  const form = { ...newForm(), key: 'ok' }
  expect(findProblems(form)).toEqual({ conditions: {}, variants: {} })
  const open = { type: 'person' as const, key: 'plan', operator: 'exact' as const }
  expect(findProblems({ ...form, conditions: [{ properties: [open], rollout_percentage: 1 }] }).conditions[0]).toBeTruthy()
  expect(findProblems({ ...form, conditions: [{ properties: [], rollout_percentage: NaN }] }).conditions[0]).toBeTruthy()
  expect(findProblems({ ...form, payload: 'hello' }).payload).toContain('JSON')
  const variant = { key: 'a', rollout_percentage: 50, payload: '' }
  const variants = findProblems({ ...form, kind: 'variants', variants: [variant, variant] })
  expect(variants.variants[1]).toContain('Another variant')
  expect(findProblems({ ...form, kind: 'variants', variants: [variant] }).variantSum).toContain('50%')
  expect(evenShares(3)).toEqual([34, 33, 33])
})

test('days without calls are 0', () => {
  const [series] = toSeries([[null, 'true', 5, 2], ['2026-12-20', 'true', 5, 2]], 3, '2026-12-21')
  expect(series).toMatchObject({ label: 'On', data: [0, 5, 0], days: ['2026-12-19', '2026-12-20', '2026-12-21'], count: 5 })
})

test('every snippet asks for the flag', () => {
  for (const kind of ['boolean', 'variants', 'config'] as const) {
    const about = { key: 'my-flag', kind, variant: 'b', hasPayload: true, group: 'company', host: 'https://a.example', token: 'phc_x' }
    for (const { id, code, older } of flagSnippets(about)) {
      if (id !== 'http') expect(code, id).toContain('my-flag')
      if (older) expect(older.code, id).toContain('my-flag')
    }
  }
})
