import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

const settings = (section: string) => `/project/1/settings/${section}`
const PROJECT = '/api/environments/1/'

test('switches send only the names that PostHog uses', async () => {
  const { user, world } = renderApp(settings('autocapture'))
  const clicks = await screen.findByRole('switch', { name: 'Enable autocapture for web' })
  expect(clicks.getAttribute('aria-checked')).toBe('true')
  expect(screen.getByRole('switch', { name: 'Capture LCP' }).hasAttribute('data-disabled')).toBe(true)
  await user.click(clicks)
  // Quick clicks after each other do not undo each other.
  await user.click(screen.getByRole('switch', { name: 'Enable web vitals autocapture' }))
  await user.click(screen.getByRole('switch', { name: 'Enable dead clicks autocapture' }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', PROJECT)).toEqual([
      { settings: { autocapture_opt_out: true } },
      { settings: { autocapture_web_vitals_opt_in: true } },
      { settings: { capture_dead_clicks: true } },
    ]),
  )
  expect(clicks.getAttribute('aria-checked')).toBe('false')
  await user.click(await screen.findByRole('switch', { name: 'Capture LCP' }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({ settings: { autocapture_web_vitals_allowed_metrics: ['CLS', 'FCP', 'INP'] } }),
  )
})

test('recordings: the page of session replay', async () => {
  renderApp(settings('recordings'))
  expect(await screen.findByRole('switch', { name: /^Record/ })).toBeTruthy()
})

test('the oldest event is in days, and empty takes all events', async () => {
  const { user, world } = renderApp(settings('project'))
  const days = await screen.findByLabelText('Refuse events older than, in days')
  const save = () => user.click(within(days.closest('form') ?? document.body).getByRole('button', { name: 'Save' }))
  await user.type(days, '7')
  await save()
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT)).toHaveLength(1))
  await screen.findByText('Project settings saved')
  await user.clear(days)
  await save()
  await waitFor(() =>
    expect(sent(world, 'PATCH', PROJECT)).toEqual([{ drop_events_older_than_seconds: 604_800 }, { drop_events_older_than_seconds: null }]),
  )
})

test('old events are only deleted after the name of the project was typed', async () => {
  const { user, world } = renderApp(settings('product-analytics'))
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

test('path rules are made in a dialog, tried, moved and removed', async () => {
  const { user, world } = renderApp(settings('product-analytics'))
  const add = async (regex: string, alias: string) => {
    await user.click(await screen.findByRole('button', { name: 'Add rule' }))
    const dialog = within(await screen.findByRole('dialog', { name: 'Add path cleaning rule' }))
    await user.type(dialog.getByLabelText('Regex'), regex)
    await user.type(dialog.getByLabelText('Alias'), alias)
    await user.click(dialog.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  }
  await add('/user/\\d+', '/user/:id')
  await add('/orders$', '/all')
  await user.type(screen.getByLabelText('Try a path'), '/user/12/orders')
  expect(screen.getByLabelText('Cleaned path').textContent).toBe('/user/:id/all')
  await user.click(screen.getByRole('button', { name: 'Move rule 2 up' }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({
      path_cleaning_filters: [
        { regex: '/orders$', alias: '/all', order: 0 },
        { regex: '/user/\\d+', alias: '/user/:id', order: 1 },
      ],
    }),
  )
  await user.click(await screen.findByRole('button', { name: 'Remove rule 1' }))
  await waitFor(() => expect(within(screen.getByRole('list', { name: 'Path cleaning rules' })).getAllByRole('listitem')).toHaveLength(1))
})

test('members see the settings but cannot change them', async () => {
  const { router } = renderApp(settings('project'), (world) => setLevel(world, 1))
  await screen.findByText('Only administrators can change these settings.')
  expect(screen.queryByRole('button', { name: 'Rename project' })).toBeNull()
  await router.navigate({ to: '/project/$teamId/settings/autocapture', params: { teamId: 1 } })
  const box = await screen.findByRole('switch', { name: 'Enable autocapture for web' })
  expect(box.hasAttribute('data-disabled')).toBe(true)
})
