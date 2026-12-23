import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { LEVELS } from '@/features/auth/api'
import { INVITED } from '@/features/auth/mock'
import { renderApp } from '@/testing/render'
import { sent, TEST_PASSWORD, type World } from '@/testing/world'

const settings = (section: string) => `/project/1/settings/${section}`
const asAdmin = (world: World) => void (world.instanceAdmin = true)
type User = ReturnType<typeof renderApp>['user']

// One in the sidebar and one in the bar of phones.
const openMenu = async (user: User) =>
  user.click((await screen.findAllByRole('button', { name: /Change project/ }))[0]!)

async function pick(user: User, name: string) {
  await openMenu(user)
  await user.click(await screen.findByRole('option', { name }))
  return within(await screen.findByRole('dialog', { name }))
}

test('another organisation is made in the menu, and opens', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard', asAdmin)
  const dialog = await pick(user, 'New organisation')
  await user.type(dialog.getByLabelText('Name of the organisation'), 'Bakery')
  await user.type(dialog.getByLabelText('First project'), 'Shop')
  await user.click(dialog.getByRole('button', { name: 'Create organisation' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Install and token' })).toBeTruthy()
  expect(sent(world, 'POST', '/api/organizations/')).toEqual([{ name: 'Bakery', project_name: 'Shop' }])
  expect(router.state.location.pathname).toBe(`/project/${world.teamId}/settings/install`)
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('who does not manage the server is not offered an organisation', async () => {
  const { user } = renderApp('/project/1/dashboard')
  await openMenu(user)
  expect(await screen.findByRole('option', { name: 'New environment' })).toBeTruthy()
  expect(screen.queryByRole('option', { name: 'New organisation' })).toBeNull()
})

test('environments are made, renamed and deleted, but not the first', async () => {
  const { user, world } = renderApp(settings('project'))
  const list = within(await screen.findByRole('list', { name: 'Environments' }))
  expect(list.queryByRole('button', { name: 'Delete Production' })).toBeNull()
  await user.click(list.getByRole('button', { name: 'Rename Staging' }))
  const rename = within(await screen.findByRole('dialog', { name: 'Rename environment' }))
  const name = rename.getByLabelText<HTMLInputElement>('Name')
  expect(name.value).toBe('Staging')
  await user.clear(name)
  await user.type(name, 'Tests')
  await user.click(rename.getByRole('button', { name: 'Rename' }))
  await user.click(await list.findByRole('button', { name: 'Delete Tests' }))
  const confirm = within(await screen.findByRole('alertdialog'))
  await user.type(confirm.getByRole('textbox'), 'Tests')
  await user.click(confirm.getByRole('button', { name: /Delete/ }))
  await waitFor(() => expect(list.queryByText('Tests')).toBeNull())
  expect(world.organizations[0]?.teams.map(({ id }) => id)).toEqual([1, 2])

  const dialog = await pick(user, 'New environment')
  await user.type(dialog.getByLabelText('Name'), 'Staging')
  await user.click(dialog.getByRole('button', { name: 'Create environment' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Install and token' })).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/environments/')).toEqual([{ name: 'Staging' }])
})

test('how persons are stored and called', async () => {
  const { user, world } = renderApp(settings('persons'))
  const names = await screen.findByLabelText('Properties for the name')
  await user.type(names, 'customer{Enter} email ')
  await user.click(screen.getByRole('switch', { name: 'Do not store persons' }))
  const save = () => user.click(screen.getByRole('button', { name: 'Save changes' }))
  await save()
  await screen.findByText('Project settings saved')
  await user.clear(names)
  await save()
  const own = { person_display_name_properties: ['customer', 'email'] }
  await waitFor(() =>
    expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([
      { person_processing_opt_out: true, settings: own },
      { settings: { person_display_name_properties: null } },
    ]),
  )
})

async function changeTo(user: User, email: string, password = TEST_PASSWORD) {
  await user.click(await screen.findByRole('button', { name: 'Change e-mail address' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.type(dialog.getByLabelText('New e-mail address'), email)
  await user.type(dialog.getByLabelText('Your password'), password)
  await user.click(dialog.getByRole('button', { name: 'Change address' }))
  return dialog
}

test('another address waits for its link', async () => {
  const { user, world } = renderApp(settings('account'))
  const dialog = await changeTo(user, 'new@example.com', 'nope')
  expect(await dialog.findByText('Your current password was incorrect.')).toBeTruthy()
  await user.clear(dialog.getByLabelText('Your password'))
  await user.type(dialog.getByLabelText('Your password'), TEST_PASSWORD)
  await user.click(dialog.getByRole('button', { name: 'Change address' }))
  expect(await screen.findByText(/We sent a link to new@example.com/)).toBeTruthy()
  expect(world.user.email).toBe('robin@example.com')
})

test('without mail another address counts at once, unless somebody has it', async () => {
  const { user, world } = renderApp(settings('account'), (world) => {
    world.preflight.email_service_available = false
  })
  const dialog = await changeTo(user, INVITED)
  expect(await dialog.findByText('Another account has this address.')).toBeTruthy()
  await user.clear(dialog.getByLabelText('New e-mail address'))
  await user.type(dialog.getByLabelText('New e-mail address'), 'new@example.com')
  await user.click(dialog.getByRole('button', { name: 'Change address' }))
  expect(await screen.findByText('E-mail address changed')).toBeTruthy()
  expect(world.user.email).toBe('new@example.com')
})

test('the only owner cannot delete the account', async () => {
  const { user, world } = renderApp(settings('account'))
  await user.click(await screen.findByRole('button', { name: 'Delete account' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.type(dialog.getByLabelText('Your password'), TEST_PASSWORD)
  await user.click(dialog.getByRole('button', { name: 'Delete my account' }))
  expect(await dialog.findByText(/You are the only owner of Northwind/)).toBeTruthy()
  expect(world.signedIn).toBe(true)
})

test('whoever has no organisation and manages the server can make one', async () => {
  const { user } = renderApp('/', (world) => {
    asAdmin(world)
    world.organizations = []
    world.organizationId = null
    world.teamId = null
  })
  await user.click(await screen.findByRole('button', { name: 'New organisation' }))
  expect(await screen.findByLabelText('First project')).toBeTruthy()
})

test('a member without rights sees the environments only', async () => {
  renderApp('/project/7/settings/project', ({ organizations }) => {
    if (organizations[1]) organizations[1].membership_level = LEVELS.member
  })
  const list = within(await screen.findByRole('list', { name: 'Environments' }))
  expect(list.getByText('Default')).toBeTruthy()
  expect(list.queryByRole('button')).toBeNull()
  expect(screen.queryByRole('button', { name: 'New environment' })).toBeNull()
})
