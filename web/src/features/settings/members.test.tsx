import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, setLevel, type World } from '@/testing/world'

import { membership } from './mock'

const settings = (section: string) => `/project/1/settings/${section}`
type User = ReturnType<typeof renderApp>['user']
const menuOf = async (user: User, name: string) => user.click(await screen.findByRole('button', { name: `Actions for ${name}` }))
const choose = async (user: User, name: string | RegExp) => user.click(await screen.findByRole('menuitem', { name }))
const pathOf = (world: World, rest: string) => `/api/organizations/${world.organizationId}/${rest}`

test('an owner can make others owners', async () => {
  const { user } = renderApp(settings('members'), (world) => setLevel(world, 15))
  await menuOf(user, 'Kim Sample')
  expect(await screen.findByRole('menuitem', { name: 'Upgrade to owner' })).toBeTruthy()
  await user.keyboard('{Escape}')
})

test('administrators cannot make owners', async () => {
  const { user } = renderApp(settings('members'), (world) => setLevel(world, 8))
  await menuOf(user, 'Alex Placeholder')
  expect(await screen.findByRole('menuitem', { name: 'Upgrade to administrator' })).toBeTruthy()
  expect(screen.queryByRole('menuitem', { name: /owner/ })).toBeNull()
})

test('administrators can only see the projects of an owner, and may leave themselves', async () => {
  const { user } = renderApp(settings('members'), (world) => {
    setLevel(world, 8)
    membership(world).owners = ['u2']
  })
  await menuOf(user, 'Kim Sample')
  expect(await screen.findByRole('menuitem', { name: 'Manage project access' })).toBeTruthy()
  expect(screen.getAllByRole('menuitem')).toHaveLength(1)
  await user.keyboard('{Escape}')
  await menuOf(user, 'Robin Example')
  expect(await screen.findByRole('menuitem', { name: 'Leave organisation' })).toBeTruthy()
})

test('the only owner cannot leave', async () => {
  const { user } = renderApp(settings('members'))
  await menuOf(user, 'Robin Example')
  expect(await screen.findByRole('menuitem', { name: 'Manage project access' })).toBeTruthy()
  expect(screen.queryByRole('menuitem', { name: 'Leave organisation' })).toBeNull()
})

test('another level counts at once, but an owner is asked for', async () => {
  const { user, world } = renderApp(settings('members'))
  await menuOf(user, 'Alex Placeholder')
  await choose(user, 'Upgrade to administrator')
  await screen.findByText('Alex Placeholder is now administrator')
  await menuOf(user, 'Alex Placeholder')
  await choose(user, 'Upgrade to owner')
  expect(sent(world, 'PATCH', pathOf(world, 'members/u3/'))).toEqual([{ level: 8 }])
  await user.click(await screen.findByRole('button', { name: 'Make owner' }))
  await screen.findByText('Alex Placeholder is now owner')
  expect(sent(world, 'PATCH', pathOf(world, 'members/u3/'))).toEqual([{ level: 8 }, { level: 15 }])
})

test('the list is searched by name and address', async () => {
  const { user } = renderApp(settings('members'))
  const table = within(await screen.findByRole('table', { name: 'Members' }))
  await table.findByText('kim@example.com')
  await user.type(screen.getByRole('searchbox', { name: 'Search for members' }), 'alex@')
  expect(table.queryByText('kim@example.com')).toBeNull()
  expect(table.getByText('alex@example.com')).toBeTruthy()
  expect(table.getByText('Pending e-mail verification')).toBeTruthy()
})

test('access to projects is changed for each person', async () => {
  const { user, world } = renderApp(settings('members'), (start) => {
    const shop = start.organizations[0]?.projects[1]
    if (shop) shop.is_private = true
  })
  await menuOf(user, 'Alex Placeholder')
  await choose(user, 'Manage project access')
  await user.click(await screen.findByRole('combobox', { name: 'Access to Mobile app' }))
  await user.click(await screen.findByRole('option', { name: 'Member' }))
  await screen.findByText('Project access saved')
  expect(sent(world, 'PUT', '/api/projects/2/members/u3/')).toEqual([{ is_admin: false }])
  expect(await screen.findByText('Given for this project')).toBeTruthy()
  // Nobody can be kept out of a project that is open to all.
  await user.click(screen.getByRole('combobox', { name: 'Access to Web shop' }))
  await screen.findByRole('option', { name: 'Administrator' })
  expect(screen.queryByRole('option', { name: 'No access' })).toBeNull()
})

test('what goes on after somebody has left has to be read first', async () => {
  const { user, world } = renderApp(settings('members'), (start) => {
    membership(start).belongings = {
      shared: [{ team_id: 1, project_name: 'Web shop', scope: 'Dashboard', item_id: '4', name: 'Sales', created_at: '2026-11-01T00:00:00Z' }],
      subscriptions: [],
      api_keys: [{ label: 'Nightly', mask_value: 'phx_...1', last_used_at: null }],
    }
  })
  await menuOf(user, 'Kim Sample')
  await choose(user, 'Remove from organisation')
  const dialog = within(await screen.findByRole('dialog'))
  expect((await dialog.findByRole('link', { name: 'Sales' })).getAttribute('href')).toBe('/project/1/dashboard/4')
  expect(dialog.getByText('Nightly')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Remove' }))
  expect(sent(world, 'DELETE', pathOf(world, 'members/u2/'))).toHaveLength(0)
  await user.click(dialog.getByRole('checkbox', { name: /public links go on/ }))
  await user.click(dialog.getByRole('button', { name: 'Remove' }))
  await screen.findByText('Kim Sample was removed')
})

const row = (index: number) => screen.getByRole('textbox', { name: `E-mail address ${index}` })

test('several people are invited at once, with one message', async () => {
  const { user, world } = renderApp(settings('members'))
  await user.click(await screen.findByRole('button', { name: 'Invite team member' }))
  await user.type(await screen.findByRole('textbox', { name: 'E-mail address 1' }), 'sam@example.com')
  await user.click(screen.getByRole('button', { name: 'Add' }))
  await user.type(row(2), 'lee@example.com')
  await user.type(screen.getByRole('textbox', { name: 'Name 2' }), 'Lee')
  await user.type(screen.getByLabelText('Message (optional)'), 'Hello')
  await user.click(screen.getByRole('button', { name: 'Invite 2 team members' }))
  await screen.findByText('Invited 2 team members')
  expect(sent(world, 'POST', pathOf(world, 'invites/bulk/'))).toEqual([
    {
      invites: [
        { target_email: 'sam@example.com', name: '', level: 1, projects: [] },
        { target_email: 'lee@example.com', name: 'Lee', level: 1, projects: [] },
      ],
      message: 'Hello',
      send_email: true,
    },
  ])
})

test('an invite that the server refuses says why at its address', async () => {
  const { user } = renderApp(settings('members'))
  await user.click(await screen.findByRole('button', { name: 'Invite team member' }))
  await user.type(await screen.findByRole('textbox', { name: 'E-mail address 1' }), 'sam@example.com')
  await user.click(screen.getByRole('button', { name: 'Add' }))
  await user.type(row(2), 'broken@example.com{Enter}')
  expect(await screen.findByText('Mail to this address is refused.')).toBeTruthy()
  expect(row(1).getAttribute('aria-invalid')).toBeNull()
  expect(row(2).getAttribute('aria-invalid')).toBe('true')
})

test('an owner is only invited after a sentence', async () => {
  const { user } = renderApp(settings('members'))
  await user.click(await screen.findByRole('button', { name: 'Invite team member' }))
  await user.type(await screen.findByRole('textbox', { name: 'E-mail address 1' }), 'sam@example.com')
  await user.click(screen.getByRole('combobox', { name: 'Organisation level 1' }))
  await user.click(await screen.findByRole('option', { name: /Owner/ }))
  const send = screen.getByRole('button', { name: 'Invite 1 team member' })
  expect(send.getAttribute('aria-disabled')).toBe('true')
  await user.type(screen.getByLabelText('Confirm owner-level invites'), 'send invites')
  await waitFor(() => expect(send.getAttribute('aria-disabled')).not.toBe('true'))
})

test('without mail each invite has its link in the table', async () => {
  const { user } = renderApp(settings('members'), (world) => {
    world.preflight.email_service_available = false
  })
  await user.click(await screen.findByRole('button', { name: 'Invite team member' }))
  await user.type(await screen.findByRole('textbox', { name: 'E-mail address 1' }), 'sam@example.com{Enter}')
  await screen.findByRole('dialog', { name: 'Pass on this link' })
  await user.click(screen.getByRole('button', { name: 'Done' }))
  expect(await screen.findByRole('button', { name: 'Copy invite link for sam@example.com' })).toBeTruthy()
})

const member = (allowed: boolean) =>
  renderApp(settings('members'), (start) => {
    setLevel(start, 1)
    const [first] = start.organizations
    if (first) Object.assign(first, { members_can_invite: allowed, members_can_create_projects: allowed })
  })

test('members do not invite people by default', async () => {
  member(false)
  await screen.findByRole('heading', { level: 1, name: 'Settings - Members' })
  await screen.findByText('kim@example.com')
  const invite = screen.getByRole('button', { name: 'Invite team member' })
  expect(invite.getAttribute('aria-disabled')).toBe('true')
  expect(screen.queryByRole('button', { name: 'Download members list' })).toBeNull()
})

test('members invite members if the organisation allows it', async () => {
  const { user } = member(true)
  await user.click(await screen.findByRole('button', { name: 'Invite team member' }))
  await screen.findByRole('textbox', { name: 'E-mail address 1' })
  // There is no level to choose.
  expect(screen.queryByRole('combobox', { name: 'Organisation level 1' })).toBeNull()
})
