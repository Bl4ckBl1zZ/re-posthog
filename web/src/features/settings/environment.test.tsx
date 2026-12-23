import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

import { describeActivity } from './activity-page'
import { cleanPath } from './filters-page'

const settings = (section: string) => `/project/1/settings/${section}`
const PROJECT = '/api/environments/1/'
type User = ReturnType<typeof renderApp>['user']
const save = async (user: User) => {
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Project settings saved')
}

test('switches send only the names that PostHog uses', async () => {
  const { user, world } = renderApp(settings('autocapture'))
  const clicks = await screen.findByRole('switch', { name: 'Clicks and form changes' })
  expect(clicks.getAttribute('aria-checked')).toBe('true')
  await user.click(clicks)
  await user.click(screen.getByRole('switch', { name: 'Web vitals' }))
  await save(user)
  expect(sent(world, 'PATCH', PROJECT)).toEqual([
    { settings: { autocapture_opt_out: true, autocapture_web_vitals_opt_in: true } },
  ])
  expect(clicks.getAttribute('aria-checked')).toBe('false')
})

test('recordings: the page of session replay, with all of them', async () => {
  const { user, world } = renderApp(settings('recordings'))
  await user.click(await screen.findByRole('switch', { name: 'Record sessions' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('Recording settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ session_recording_opt_in: true }])
})

test('retention is in days, and empty takes all events', async () => {
  const { user, world } = renderApp(settings('retention'))
  const events = await screen.findByLabelText('Refuse events older than, in days')
  await user.type(events, '7')
  await save(user)
  await user.clear(events)
  await save(user)
  const bodies = sent(world, 'PATCH', PROJECT)
  expect(bodies).toEqual([{ drop_events_older_than_seconds: 604_800 }, { drop_events_older_than_seconds: null }])
})

test('old events are only deleted after the name of the project was typed', async () => {
  const { user, world } = renderApp(settings('retention'))
  await user.type(await screen.findByLabelText('Delete events after, in days'), '90')
  await user.click(screen.getByRole('button', { name: 'Turn on deletion' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  const confirm = dialog.getByRole('button', { name: 'Delete old events' })
  expect(confirm).toHaveProperty('disabled', true)
  expect(sent(world, 'PATCH', PROJECT)).toEqual([])
  const name = dialog.getByText(/^Type/).querySelector('span')?.textContent ?? ''
  await user.type(dialog.getByRole('textbox'), name)
  await user.click(confirm)
  await screen.findByText('On. Events are deleted when they are more than 90 days old.')
  // Off again needs no question, since nothing is lost.
  await user.click(await screen.findByRole('button', { name: 'Keep all events' }))
  await screen.findByText('Off. All events are kept.')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ event_retention_days: 90 }, { event_retention_days: null }])
})

test('path rules are tried and saved in their order', async () => {
  const { user, world } = renderApp(settings('filters'))
  await user.click(await screen.findByRole('button', { name: 'Add rule' }))
  expect(screen.getByRole('button', { name: 'Save changes' })).toHaveProperty('disabled', true)
  await user.type(screen.getByLabelText('Pattern 1'), '/user/\\d+')
  await user.type(screen.getByLabelText('Replacement 1'), '/user/:id')
  await user.type(screen.getByLabelText('Try a path'), '/user/12/orders')
  expect(screen.getByText('Becomes /user/:id/orders')).toBeTruthy()
  await save(user)
  expect(sent(world, 'PATCH', PROJECT)).toEqual([
    { path_cleaning_filters: [{ regex: '/user/\\d+', alias: '/user/:id', order: 0 }] },
  ])
  expect(cleanPath('/a', [{ regex: '(?i)a' }, { regex: '(' }])).toBeNull()
})

test('events that are dropped are shown, and each rule can be taken away', async () => {
  const drop = (value: string) => ({ type: 'condition', field: 'event_name', operator: 'exact', value })
  const { user, world, router } = renderApp(settings('account'))
  await screen.findByLabelText('Name')
  const body = JSON.stringify({ settings: { event_filter: { type: 'or', children: [drop('noise'), drop('ping')] } } })
  const headers = { 'Content-Type': 'application/json' }
  await fetch(new Request(new URL(PROJECT, window.location.origin), { method: 'PATCH', headers, body }))
  await router.navigate({ to: '/project/$teamId/settings/filters', params: { teamId: 1 } })
  await user.click(await screen.findByRole('button', { name: 'Store events again where the event is “noise”' }))
  await screen.findByText('Rule removed')
  expect(screen.queryByText('the event is “noise”')).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Store events again where the event is “ping”' }))
  await waitFor(() => expect(screen.queryByText('Events that are not stored')).toBeNull())
  expect(sent(world, 'PATCH', PROJECT).slice(1)).toEqual([
    { settings: { event_filter: { type: 'or', children: [drop('ping')] } } },
    { settings: { event_filter: null } },
  ])
})

test('members see the settings but cannot change them', async () => {
  renderApp(settings('recordings'), (world) => setLevel(world, 1))
  await screen.findByText('Only administrators can change these settings.')
  expect(screen.queryByRole('button', { name: 'Save changes' })).toBeNull()
})

test('activity comes in pages', async () => {
  const { user } = renderApp(settings('activity'))
  const table = await screen.findByRole('table', { name: 'Activity' })
  expect((await within(table).findAllByText('Project settings updated: timezone, app urls')).length).toBe(25)
  await user.click(screen.getByRole('button', { name: /more/i }))
  expect(await screen.findAllByText('Project created')).toHaveLength(30)
  expect(describeActivity({ scope: 'NewThing', activity: 'made_public', detail: {} })).toBe('New thing made public')
  const renamed = { scope: 'HogFunction', activity: 'updated', detail: { name: 'Orders', fields: ['url'] } }
  expect(describeActivity(renamed)).toBe('Destination “Orders” updated: url')
})

test('activity is for administrators', async () => {
  renderApp(settings('activity'), (world) => setLevel(world, 1))
  expect(await screen.findByText('Only administrators can see this.')).toBeTruthy()
})
