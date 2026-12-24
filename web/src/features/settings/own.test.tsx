import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { LEVELS } from '@/features/auth/api'
import { INVITED } from '@/features/auth/mock'
import { renderApp } from '@/testing/render'
import { chooseInSubmenu } from '@/testing/submenu'
import { sent, TEST_PASSWORD, type World } from '@/testing/world'

const settings = (section: string) => `/project/1/settings/${section}`
const asAdmin = (world: World) => void (world.instanceAdmin = true)
type User = ReturnType<typeof renderApp>['user']

/** Opens a list in the menu above the sidebar, such as that of the organisation. */
async function openList(user: User, list: string) {
  // One in the sidebar and one in the bar of phones.
  const [menu] = await screen.findAllByRole('button', { name: /Change project/ })
  if (!menu) throw new Error('There is no menu')
  await user.click(menu)
  await user.click(await screen.findByRole('menuitem', { name: list }))
}

async function pick(user: User, list: string, name: string) {
  await openList(user, list)
  await chooseInSubmenu(name)
  return within(await screen.findByRole('dialog', { name }))
}

test('another organisation is made in the menu, and opens', async () => {
  const { user, world } = renderApp('/project/1/dashboard', asAdmin)
  const dialog = await pick(user, 'Northwind', 'New organisation')
  await user.type(dialog.getByLabelText('Name of the organisation'), 'Bakery')
  await user.type(dialog.getByLabelText('First project'), 'Shop')
  await user.click(dialog.getByRole('button', { name: 'Create organisation' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/organizations/')).toEqual([{ name: 'Bakery', project_name: 'Shop' }]))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('who does not manage the server is not offered an organisation', async () => {
  const { user } = renderApp('/project/1/dashboard')
  await openList(user, 'Northwind')
  await screen.findByRole('menuitem', { name: 'Side project' })
  expect(screen.queryByRole('menuitem', { name: 'New organisation' })).toBeNull()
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

  await user.click(await screen.findByRole('button', { name: 'New environment' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'New environment' }))
  await user.type(dialog.getByLabelText('Name'), 'Staging')
  await user.click(dialog.getByRole('button', { name: 'Create environment' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/projects/1/environments/')).toEqual([{ name: 'Staging' }]))
})

test('how persons are stored and called', async () => {
  const { user, world, router } = renderApp(settings('product-analytics'))
  const names = await screen.findByLabelText('Properties for the name')
  const form = within(names.closest('form') ?? document.body)
  await user.type(names, 'customer{Enter} email ')
  // What was typed counts when somebody goes on.
  await user.tab()
  await user.click(form.getByRole('button', { name: 'Save' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([{ settings: { person_display_name_properties: ['customer', 'email'] } }])
  await router.navigate({ to: '/project/$teamId/settings/privacy', params: { teamId: 1 } })
  await user.click(await screen.findByRole('switch', { name: 'Do not store persons' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/environments/1/').at(-1)).toEqual({ person_processing_opt_out: true }))
})

async function changeTo(user: User, email: string, password = TEST_PASSWORD) {
  await user.click(await screen.findByRole('button', { name: 'Change e-mail address' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.type(dialog.getByLabelText('New e-mail address'), email)
  await user.type(dialog.getByLabelText('Your password'), password)
  await user.click(dialog.getByRole('button', { name: 'Change address' }))
  return dialog
}

test('another address waits for its link, and can be given up', async () => {
  const { user, world } = renderApp(settings('account'))
  const dialog = await changeTo(user, 'new@example.com', 'nope')
  expect(await dialog.findByText('Your current password was incorrect.')).toBeTruthy()
  await user.clear(dialog.getByLabelText('Your password'))
  await user.type(dialog.getByLabelText('Your password'), TEST_PASSWORD)
  await user.click(dialog.getByRole('button', { name: 'Change address' }))
  expect(await screen.findByText(/We sent a link to new@example.com/)).toBeTruthy()
  expect(world.user.email).toBe('robin@example.com')
  await user.click(await screen.findByRole('button', { name: 'Cancel change' }))
  await screen.findByText('Your address stays as it is')
  await waitFor(() => expect(screen.queryByText(/We sent a link to new@example.com/)).toBeNull())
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
  const { user, world } = renderApp(settings('account-danger-zone'))
  await user.click(await screen.findByRole('button', { name: 'Delete account' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.type(dialog.getByLabelText('Your password'), TEST_PASSWORD)
  await user.click(dialog.getByRole('button', { name: 'Delete my account' }))
  expect(await dialog.findByText(/You are the only owner of Northwind/)).toBeTruthy()
  expect(world.signedIn).toBe(true)
})

test('a device is signed out after a question', async () => {
  const { user, world } = renderApp(settings('account'))
  const table = within(await screen.findByRole('table', { name: 'Web sessions' }))
  expect(await table.findByText('Hamburg, Germany')).toBeTruthy()
  expect(table.getByText('Password and second factor')).toBeTruthy()
  // Not this browser itself.
  expect(table.queryByRole('button', { name: 'Sign out Chrome 143 on Windows' })).toBeNull()
  await user.click(table.getByRole('button', { name: 'Sign out Safari 26 on iOS' }))
  expect(sent(world, 'DELETE', '/api/users/@me/login_sessions/s2/')).toHaveLength(0)
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Sign out' }))
  await screen.findByText('Signed out there')
  expect(table.queryByText('Safari 26 on iOS')).toBeNull()
  await user.click(await screen.findByRole('button', { name: 'Sign out everywhere else' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Sign out everywhere else' }))
  await waitFor(() => expect(table.queryByText('Firefox 146 on Linux')).toBeNull())
  expect(screen.getByRole('button', { name: 'Sign out everywhere else' }).getAttribute('aria-disabled')).toBe('true')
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

test('a project moves to another organisation only after its name was typed', async () => {
  const { user, world } = renderApp(settings('danger-zone'), ({ organizations }) => {
    if (organizations[1]) organizations[1].membership_level = LEVELS.admin
  })
  const move = await screen.findByRole('button', { name: 'Move Web shop' })
  expect(move.getAttribute('aria-disabled')).toBe('true')
  await user.click(screen.getByRole('combobox', { name: 'Organisation' }))
  await user.click(await screen.findByRole('option', { name: 'Side project' }))
  await user.click(move)
  const dialog = within(await screen.findByRole('alertdialog', { name: 'Move Web shop to Side project?' }))
  expect(dialog.getByRole('button', { name: 'Move project' })).toHaveProperty('disabled', true)
  await user.type(dialog.getByRole('textbox'), 'Web shop')
  expect(dialog.getByRole('button', { name: 'Move project' })).toHaveProperty('disabled', false)
  expect(sent(world, 'POST', '/api/projects/1/move/')).toEqual([])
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
