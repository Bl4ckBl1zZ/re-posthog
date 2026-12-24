import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { ownSettings } from '@/features/auth/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { readNotifications } from './api'
import { shell } from './mock'

const PAGE = '/project/1/settings/notifications'
const heading = () => screen.findByRole('heading', { level: 1, name: 'Notifications' })

test('without a choice, somebody only hears of mentions and new members', () => {
  expect(readNotifications({})).toEqual({
    mentions: true,
    issue_assigned: false,
    pipeline_failed: 'none',
    pipeline_failures: 5,
    weekly_digest: false,
    weekly_errors: false,
    weekly_web: false,
    muted_teams: [],
    member_joined_off: [],
  })
})

test('mentions and new members can be switched off, and what others have stored stays', async () => {
  const { user, world } = renderApp(PAGE, (start) => {
    ownSettings(start).value = { notifications: { from_elsewhere: 1 } }
  })
  await heading()
  const last = () => sent(world, 'PATCH', '/api/users/@me/').at(-1)
  await user.click(screen.getByRole('switch', { name: 'Mentions' }))
  await waitFor(() => expect(last()).toMatchObject({ settings: { notifications: { mentions: false, member_joined_off: [], from_elsewhere: 1 } } }))
  const members = within(screen.getByRole('group', { name: 'New members' }))
  await user.click(members.getByRole('checkbox', { name: 'Side project' }))
  const id = world.organizations[1]?.id
  await waitFor(() => expect(last()).toMatchObject({ settings: { notifications: { mentions: false, member_joined_off: [id], from_elsewhere: 1 } } }))
})

test('mails are chosen one by one', async () => {
  const { user, world } = renderApp(PAGE)
  await heading()
  expect(screen.getByRole('navigation', { name: 'Settings' })).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Weekly digest' }))
  const last = () => sent(world, 'PATCH', '/api/users/@me/').at(-1)
  await waitFor(() =>
    expect(last()).toMatchObject({ settings: { notifications: { weekly_digest: true, issue_assigned: false, pipeline_failed: 'none' } } }),
  )
  // The number of failures only matters to those who want to hear of them.
  expect(screen.queryByLabelText('After')).toBeNull()
  await user.click(screen.getByRole('combobox', { name: 'Failing destinations' }))
  await user.click(await screen.findByRole('option', { name: 'Those that I have made' }))
  await waitFor(() => expect(last()).toMatchObject({ settings: { notifications: { pipeline_failed: 'own' } } }))
  expect(await screen.findByLabelText('After')).toBeTruthy()
  await user.click(screen.getByRole('checkbox', { name: 'Mobile app' }))
  await waitFor(() => expect(last()).toMatchObject({ settings: { notifications: { weekly_digest: true, muted_teams: [2] } } }))
})

test('a reminder is made and taken away', async () => {
  const { user, world } = renderApp(PAGE)
  await heading()
  await user.click(await screen.findByRole('button', { name: 'New reminder' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'New reminder' }))
  await user.type(dialog.getByLabelText('Remind me of'), 'Look at the test')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await screen.findByText('Look at the test')
  const [made] = sent(world, 'POST', '/api/projects/1/reminders/')
  expect(made).toMatchObject({ title: 'Look at the test', frequency: 'once' })
  // Nine by the clock of the project, which is in Berlin.
  expect(new Intl.DateTimeFormat('de', { timeZone: 'Europe/Berlin', timeStyle: 'short' }).format(new Date(String(made?.next_at)))).toBe('09:00')
  await user.click(screen.getByRole('button', { name: 'Delete Look at the test' }))
  await waitFor(() => expect(shell(world).reminders).toEqual([]))
})

test('the address of PostHog leads here', async () => {
  const { router } = renderApp('/project/1/settings/user-notifications')
  await heading()
  expect(router.state.location.pathname).toBe(PAGE)
})
