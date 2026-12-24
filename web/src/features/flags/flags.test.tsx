import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import type { FeatureFlag, ScheduledChange, SchedulePayload } from './api'
import { describeCron, nextRun } from './cron'
import { flags } from './mock'
import { evenShares, findProblems, newForm, toChange, toForm } from './model'
import { upcoming } from './schedule-plan'
import { flagSnippets } from './snippets'

const LIST = '/project/1/feature_flags'
const API = '/api/projects/1/feature_flags/'

test('finds a flag and disables it after asking', async () => {
  const { user, world } = renderApp(LIST)
  await user.type(await screen.findByLabelText('Search flags'), 'checkout')
  await waitFor(() => expect(screen.queryByText('dark-mode')).toBeNull())
  await user.click(await screen.findByRole('switch', { name: /^Enabled\s?: new-checkout$/ }))
  const dialog = await screen.findByRole('dialog', { name: 'Disable this flag?' })
  expect(sent(world, 'PATCH', `${API}21/`)).toEqual([])
  await user.click(within(dialog).getByRole('button', { name: 'Disable only' }))
  expect(await screen.findByRole('switch', { name: /^Disabled\s?: new-checkout$/ })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}21/`)).toEqual([{ active: false }])
})

test('the filters of the list are in the address', async () => {
  const { world } = renderApp(`${LIST}?state=stale&type=boolean`)
  expect(await screen.findByText('dark-mode')).toBeTruthy()
  const query = world.requests.find(({ path }) => path === API)?.query
  expect(query).toContain('active=STALE')
  expect(query).toContain('type=boolean')
})

test('changes the tags of several flags and deletes them', async () => {
  const { user, world } = renderApp(LIST)
  const row = await screen.findByRole('row', { name: /dark-mode/ })
  await user.click(within(row).getByRole('checkbox', { name: 'Select this row' }))
  await user.click(await screen.findByRole('button', { name: 'Update tags' }))
  const dialog = await screen.findByRole('dialog', { name: 'Update tags of 1 flag' })
  expect(within(dialog).getByRole('combobox', { name: 'Tags' })).toBeTruthy()
  await user.click(within(dialog).getByRole('button', { name: 'Cancel' }))
  await user.click(screen.getByRole('button', { name: 'Delete selected' }))
  const question = await screen.findByRole('alertdialog', { name: 'Delete 1 feature flag?' })
  await user.click(within(question).getByRole('button', { name: /Delete/ }))
  await waitFor(() => expect(sent(world, 'POST', `${API}bulk_delete/`)).toEqual([{ ids: [22] }]))
  await waitFor(() => expect(screen.queryByText('dark-mode')).toBeNull())
})

test('makes a flag from scratch, and shows a taken key at its field', async () => {
  const { user, world, router } = renderApp(`${LIST}/templates`)
  await user.click(await screen.findByRole('link', { name: /Start from scratch/ }))
  await user.click(await screen.findByRole('button', { name: 'Save' }))
  expect(await screen.findByText('A flag needs a key.')).toBeTruthy()
  const key = screen.getByLabelText('Flag key')
  await user.type(key, 'dark-mode')
  expect(await screen.findByText(/with this key already exists/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(sent(world, 'POST', API)).toEqual([])
  await user.clear(key)
  await user.type(key, 'fast search')
  const share = screen.getByLabelText('Rollout percentage')
  await user.clear(share)
  await user.type(share, '25')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(router.state.location.pathname).toMatch(/feature_flags\/\d+$/))
  expect(sent(world, 'POST', API).at(-1)).toMatchObject({
    key: 'fast-search',
    active: true,
    filters: { groups: [{ properties: [], rollout_percentage: 25, variant: null }], multivariate: null },
  })
})

test('an edit sends only what changed, with the version that was edited', async () => {
  const { user, world } = renderApp(`${LIST}/21/edit`)
  await user.type(await screen.findByDisplayValue('Checkout on one page'), '!')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByRole('tab', { name: 'Overview' })
  const [body] = sent(world, 'PATCH', `${API}21/`)
  expect(Object.keys(body ?? {}).toSorted()).toEqual(['name', 'original_flag', 'version'])
  expect(body).toMatchObject({ name: 'Checkout on one page!', version: 4 })
})

test('a flag that cannot be read can be replaced', async () => {
  const { user, world } = renderApp(`${LIST}/26/edit`)
  expect(await screen.findByText(/cannot be read/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('tab', { name: 'Overview' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}26/`)[0]).toMatchObject({ filters: { groups: [{ rollout_percentage: 0 }] } })
})

test('shows usage, code, insights and history, and brings back a version', async () => {
  const { user, world } = renderApp(`${LIST}/22`)
  expect(await screen.findByText('Who uses dark mode')).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Code' }))
  expect((await screen.findByRole('region', { name: 'JavaScript code' })).textContent).toContain('dark-mode')
  await user.click(screen.getByRole('tab', { name: 'History' }))
  await user.click(await screen.findByRole('button', { name: 'Restore version 2' }))
  const dialog = await screen.findByRole('dialog', { name: 'Restore version 2?' })
  await user.click(within(dialog).getByRole('button', { name: 'Restore this version' }))
  await waitFor(() => expect(sent(world, 'POST', `${API}22/restore_version/`)).toEqual([{ version: 2 }]))
})

test('the totals of the usage name what people got', async () => {
  renderApp(`${LIST}/21?tab=usage`)
  expect(await screen.findByRole('cell', { name: 'short' })).toBeTruthy()
})

test('tests a flag for somebody whom nobody knows, and for all ids of a person', async () => {
  const { user, world } = renderApp(`${LIST}/21?tab=test`)
  await user.click(await screen.findByRole('combobox', { name: 'Select person' }))
  await user.keyboard('kim')
  await user.click(await screen.findByRole('option', { name: /Use this distinct ID/ }))
  await user.click(await screen.findByRole('button', { name: 'Test evaluation' }))
  expect(await screen.findByText('Matched condition set 1')).toBeTruthy()
  expect(screen.getByText('Condition #1')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Clear' }))
  await user.click(screen.getByRole('combobox', { name: 'Select person' }))
  await user.click(await screen.findByRole('option', { name: /ada@example.com/ }))
  await user.click(await screen.findByRole('button', { name: 'Test all 3 distinct IDs' }))
  expect(await screen.findByText('Results by distinct ID')).toBeTruthy()
  expect(sent(world, 'POST', `${API}21/test_evaluation/`).map(({ distinct_id: id }) => id)).toEqual(['kim', 'user-1', 'anonymous-1', 'anonymous-2'])
})

test('copies a flag to another project', async () => {
  const { user, world } = renderApp(`${LIST}/22?tab=projects`)
  await user.click(await screen.findByRole('combobox', { name: 'Destination project' }))
  await user.click(await screen.findByRole('option', { name: 'Mobile app' }))
  // It is there already.
  await user.click(await screen.findByRole('button', { name: 'Update' }))
  await waitFor(() => expect(sent(world, 'POST', `${API}22/copy/`)[0]).toMatchObject({ target_project_ids: [2], disable_copied_flag: false }))
})

test('schedules a change that repeats, pauses it, goes on and deletes it', async () => {
  const { user, world } = renderApp(`${LIST}/22?tab=schedule`)
  expect(await screen.findByText('No scheduled changes yet')).toBeTruthy()
  await user.click(await screen.findByRole('combobox', { name: 'Repeats' }))
  await user.click(await screen.findByRole('option', { name: 'Custom (cron)' }))
  await user.type(await screen.findByLabelText('Cron expression'), '0 9 * * 1-5')
  expect(await screen.findByText('At 09:00, Monday through Friday')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Schedule' }))
  await user.click(await screen.findByRole('button', { name: 'Pause recurring' }))
  expect(await screen.findByText('Paused')).toBeTruthy()
  expect(flags(world).schedule.at(-1)).toMatchObject({
    record_id: '22',
    model_name: 'FeatureFlag',
    payload: { operation: 'update_status', value: false },
    is_recurring: false,
    cron_expression: '0 9 * * 1-5',
  })
  await user.click(await screen.findByRole('button', { name: 'Resume recurring' }))
  await user.click(await screen.findByRole('button', { name: 'Edit' }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit scheduled change' })
  await user.click(within(dialog).getByRole('switch', { name: 'Flag will be disabled' }))
  await user.click(within(dialog).getByRole('button', { name: 'Save changes' }))
  await waitFor(() => expect(flags(world).schedule.at(-1)).toMatchObject({ payload: { value: true }, is_recurring: true }))
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  expect(await screen.findByText('No scheduled changes yet')).toBeTruthy()
})

test('a pair of schedules enables and disables', async () => {
  const { user, world } = renderApp(`${LIST}/22?tab=schedule`)
  await user.click(await screen.findByRole('combobox', { name: 'Repeats' }))
  await user.click(await screen.findByRole('option', { name: /Business hours/ }))
  await user.click(await screen.findByRole('button', { name: 'Schedule pair' }))
  await waitFor(() =>
    expect(sent(world, 'POST', '/api/projects/1/scheduled_changes/')).toMatchObject([
      { cron_expression: '0 9 * * 1-5', payload: { value: true }, is_recurring: true },
      { cron_expression: '0 17 * * 1-5', payload: { value: false }, is_recurring: true },
    ]),
  )
})

test('makes an early access feature, releases it and shows who joined', async () => {
  const { user, world } = renderApp('/project/1/early_access_features')
  await user.click(await screen.findByRole('link', { name: 'New feature' }))
  await user.type(await screen.findByLabelText('Name'), 'Dark mode')
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  expect(await screen.findByText(/already exists/)).toBeTruthy()
  await user.type(screen.getByLabelText('Name'), ' 2')
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  await user.click(await screen.findByRole('button', { name: /Release/ }))
  await user.click(await screen.findByRole('menuitem', { name: /Beta/ }))
  await waitFor(() => expect(flags(world).early[0]?.stage).toBe('beta'))
  expect(await screen.findByRole('tab', { name: 'Opted-In Users (3)' })).toBeTruthy()
  expect(screen.getByRole('tab', { name: 'Opted-Out Users (1)' })).toBeTruthy()
  // Not what the server has kept from before: the lists below are always new.
  expect(sent(world, 'POST', '/api/environments/1/query/')).toContainEqual(expect.objectContaining({ refresh: 'force_blocking' }))
})

test('general availability is asked about', async () => {
  const id = 'e0000000-0000-4000-8000-000000000001'
  const { user, world } = renderApp(`/project/1/early_access_features/${id}?edit=true`)
  await user.click(await screen.findByRole('combobox', { name: 'Stage of the feature' }))
  await user.click(await screen.findByRole('option', { name: 'General availability' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  const dialog = await screen.findByRole('dialog', { name: 'Promote to general availability?' })
  await user.click(within(dialog).getByRole('checkbox', { name: /Roll out to all users/ }))
  await user.click(within(dialog).getByRole('button', { name: 'Promote to GA' }))
  expect(await screen.findByText(/can no longer be edited/)).toBeTruthy()
  expect(sent(world, 'PATCH', `/api/projects/1/early_access_feature/${id}/`)[0]).toMatchObject({ stage: 'general-availability', rollout_to_all: true })
})

test('old addresses of early access features still work', async () => {
  const { router } = renderApp('/project/1/early_access_features?feature=e0000000-0000-4000-8000-000000000001')
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/early_access_features/e0000000-0000-4000-8000-000000000001'))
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
  const empty = { ...variant, rollout_percentage: NaN }
  expect(findProblems({ ...form, kind: 'variants', variants: [empty] }).variantSum).toBeTruthy()
  expect(evenShares(3)).toEqual([34, 33, 33])
})

test('cron expressions in words and in time', () => {
  expect(describeCron('0 9 * * 1-5')).toBe('At 09:00, Monday through Friday')
  expect(describeCron('*/15 * * * *')).toBe('Every 15 minutes')
  expect(describeCron('0 9 * *')).toBeUndefined()
  expect(describeCron('61 9 * * *')).toBeUndefined()
  // A Friday evening in Berlin, so the next one is on Monday.
  expect(nextRun('0 9 * * 1-5', new Date('2026-12-18T20:00:00Z'), 'Europe/Berlin')?.toISOString()).toBe('2026-12-21T08:00:00.000Z')
  expect(nextRun('0 0 31 2 *', new Date('2026-12-18T20:00:00Z'), 'UTC')).toBeNull()
})

test('the plan of a flag says how far it reaches after each change', () => {
  const change = (id: number, scheduled_at: string, payload: SchedulePayload, more: Partial<ScheduledChange> = {}): ScheduledChange => ({
    id,
    record_id: '1',
    payload,
    scheduled_at,
    executed_at: null,
    failure_reason: null,
    created_by: null,
    is_recurring: false,
    recurrence_interval: null,
    cron_expression: null,
    timezone: null,
    end_date: null,
    last_executed_at: null,
    ...more,
  })
  const flag = stored({ active: false, filters: { groups: [{ properties: [], rollout_percentage: 10, variant: null }] } })
  const plan = upcoming(
    [
      change(1, '2026-12-20T09:00:00Z', { operation: 'update_status', value: true }),
      change(2, '2026-12-22T09:00:00Z', { operation: 'add_release_condition', value: { groups: [{ properties: [], rollout_percentage: 50, variant: null }] } }),
      change(3, '2026-12-19T09:00:00Z', { operation: 'update_status', value: true }, { recurrence_interval: 'daily' }),
    ],
    flag,
    'UTC',
    new Date('2026-12-18T09:00:00Z'),
  )
  // The third is paused.
  expect(plan.map(({ active, rollout }) => [active, rollout])).toEqual([
    [true, 10],
    [true, 50],
  ])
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
