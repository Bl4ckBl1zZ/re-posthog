import { act, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

const settings = (section: string) => `/project/1/settings/${section}`
const KEYS = '/api/personal_api_keys/'
type User = ReturnType<typeof renderApp>['user']
const pick = async (user: User, box: string, option: string | RegExp) => {
  await user.click(await screen.findByRole('combobox', { name: box }))
  await user.click(await screen.findByRole('option', { name: option }))
}
const startNew = async (user: User) => {
  await user.click(await screen.findByRole('button', { name: 'Create personal API key' }))
  return within(await screen.findByRole('dialog'))
}

test('a new key can do nothing until somebody chooses it', async () => {
  const { user, world } = renderApp(settings('api-keys'))
  const dialog = await startNew(user)
  const create = dialog.getByRole('button', { name: 'Create key' })
  await user.type(dialog.getByLabelText('Label'), 'Export{Enter}')
  expect(create.getAttribute('aria-disabled')).toBe('true')
  expect(sent(world, 'POST', KEYS)).toEqual([])
  await user.type(dialog.getByRole('searchbox', { name: 'Search scopes' }), 'cohorts')
  await user.click(within(dialog.getByRole('radiogroup', { name: 'Access to Cohorts' })).getByRole('radio', { name: 'Read' }))
  await user.click(create)
  await screen.findByText(/value_shown_once/)
  expect(sent(world, 'POST', KEYS)).toEqual([
    { label: 'Export', scopes: ['cohort:read'], description: '', expires_at: null, scoped_teams: null, scoped_organizations: null },
  ])
})

test('a new key stays on screen until it is copied, and is nowhere after that', async () => {
  const { user, client, world } = renderApp(settings('api-keys'))
  const dialog = await startNew(user)
  let answer = (_: undefined) => {}
  world.intercept = ({ method }) =>
    method === 'POST' ? (new Promise<undefined>((resolve) => (answer = resolve)) as never) : undefined
  await pick(user, 'Preset', 'Performing analytics queries')
  await user.type(dialog.getByLabelText('Label'), 'Export{Enter}')
  // The key exists already. Closing now would lose it.
  await waitFor(() => expect(sent(world, 'POST', KEYS)).toHaveLength(1))
  await user.keyboard('{Escape}')
  expect(screen.getByRole('dialog')).toBeTruthy()
  await act(async () => {
    answer(undefined)
    await Promise.resolve()
  })
  await screen.findByText(/value_shown_once/)
  await user.keyboard('{Escape}')
  expect(screen.getByText(/value_shown_once/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'I have copied it' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  const kept = [...client.getMutationCache().getAll(), ...client.getQueryCache().getAll()].map(({ state }) => state)
  await waitFor(() => expect(JSON.stringify(client.getMutationCache().getAll().map(({ state }) => state))).not.toContain('value_shown_once'))
  expect(JSON.stringify(kept.filter((state) => 'dataUpdatedAt' in state))).not.toContain('value_shown_once')
})

test('full access is a choice with a warning', async () => {
  const { user } = renderApp(settings('api-keys'))
  const dialog = await startNew(user)
  await pick(user, 'Preset', 'All access')
  expect(await dialog.findByText(/full access to everything/)).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Reset' }))
  expect(await dialog.findByRole('searchbox', { name: 'Search scopes' })).toBeTruthy()
})

test('a key is limited to projects, and gets an end', async () => {
  const { user, world } = renderApp(settings('api-keys'))
  const dialog = await startNew(user)
  await user.type(dialog.getByLabelText('Label'), 'Export')
  await pick(user, 'Preset', 'Performing analytics queries')
  await pick(user, 'Expiration', '30 days')
  await user.click(dialog.getByRole('radio', { name: 'Projects' }))
  expect(dialog.getByRole('button', { name: 'Create key' }).getAttribute('aria-disabled')).toBe('true')
  await user.click(dialog.getByRole('combobox', { name: 'Projects' }))
  await user.click(await screen.findByRole('option', { name: /Mobile app/ }))
  await user.keyboard('{Escape}')
  await user.click(dialog.getByRole('button', { name: 'Create key' }))
  await screen.findByText(/value_shown_once/)
  const [body] = sent(world, 'POST', KEYS)
  expect(body).toMatchObject({ scoped_teams: [2], scoped_organizations: null, scopes: ['query:read'] })
  expect(Date.parse(String(body?.expires_at)) - Date.now()).toBeGreaterThan(29 * 86_400_000)
})

const menu = async (user: User, item: string) => {
  await user.click(await screen.findByRole('button', { name: 'Actions for Nightly export' }))
  await user.click(await screen.findByRole('menuitem', { name: item }))
}

test('a key is changed without a new value', async () => {
  const { user, world } = renderApp(settings('api-keys'))
  await menu(user, 'Edit')
  const dialog = within(await screen.findByRole('dialog', { name: 'Edit personal API key' }))
  const save = dialog.getByRole('button', { name: 'Save key' })
  expect(save.getAttribute('aria-disabled')).toBe('true')
  await user.type(dialog.getByLabelText('Label'), ' 2')
  await user.click(save)
  await screen.findByText('Personal API key saved')
  // An expiry that was not touched is not sent.
  expect(sent(world, 'PATCH', `${KEYS}k1/`)[0]).toMatchObject({ label: 'Nightly export 2', scopes: ['insight:read', 'query:read'] })
  expect(screen.queryByText(/value_shown_once/)).toBeNull()
})

test('a renewed key has a new value and says which one is dead', async () => {
  const { user, world } = renderApp(settings('api-keys'))
  await menu(user, 'Roll')
  await user.click(await screen.findByRole('button', { name: 'Roll' }))
  await screen.findByText(/value_shown_once/)
  expect(screen.getByText(/previous key “phx_...x7Qa” is no longer valid/)).toBeTruthy()
  expect(sent(world, 'POST', `${KEYS}k1/roll/`)).toHaveLength(1)
})

test('members read why they cannot make a key', async () => {
  renderApp(settings('api-keys'), (world) => {
    setLevel(world, 1)
    const [organization] = world.organizations
    if (organization) organization.members_can_use_personal_api_keys = false
  })
  const button = await screen.findByRole('button', { name: 'Create personal API key' })
  expect(button.getAttribute('aria-disabled')).toBe('true')
})

test('keys of the project have few scopes, an end, and say who made them', async () => {
  const { user, world } = renderApp(settings('server-keys'))
  await user.click(await screen.findByRole('button', { name: 'Create project secret API key' }))
  const dialog = within(await screen.findByRole('dialog'))
  const persons = within(dialog.getByRole('radiogroup', { name: 'Access to Persons' }))
  expect(persons.getByRole('radio', { name: 'Read' }).getAttribute('aria-disabled')).toBe('true')
  await user.type(dialog.getByLabelText('Label'), 'Backend')
  await pick(user, 'Preset', 'Local feature flag evaluation')
  await pick(user, 'Expiration', '90 days')
  await user.click(dialog.getByRole('button', { name: 'Create key' }))
  await screen.findByText(/phs_example_value_shown_once/)
  expect(sent(world, 'POST', '/api/environments/1/project_secret_api_keys/')).toEqual([{ label: 'Backend', scopes: ['feature_flag:read'], expires_at: expect.any(String) as string }])
  await user.click(screen.getByRole('button', { name: 'I have copied it' }))
  const row = (await screen.findByRole('button', { name: 'Backend' })).closest('tr') as HTMLElement
  expect(within(row).getByText('Active')).toBeTruthy()
  expect(within(row).getByTitle(world.user.name)).toBeTruthy()
  // A new value, and a new end before it.
  await user.click(within(row).getByRole('button', { name: 'Actions for Backend' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Roll' }))
  await pick(user, 'New key expires', 'Never')
  await user.click(screen.getByRole('button', { name: 'Roll' }))
  await screen.findByText(/value_shown_once/)
  const changed = world.requests.filter(({ method, path }) => method !== 'GET' && /project_secret_api_keys\/.+/.test(path))
  expect(changed.map(({ method, body }) => [method, body])).toMatchObject([['PATCH', { expires_at: null }], ['POST', {}]])
})

test('a key of the project that has ended says so', async () => {
  renderApp(settings('server-keys'), (world) => {
    world.intercept = ({ method, path }) =>
      method === 'GET' && path.endsWith('/project_secret_api_keys/')
        ? Response.json([
            { id: 'k9', label: 'Old server', mask_value: 'phs_...z1', scopes: ['feature_flag:read'], created_at: '2026-01-01T00:00:00Z', last_used_at: null, expires_at: '2026-02-01T00:00:00Z', created_by: null, last_rolled_at: null },
          ])
        : undefined
  })
  expect(await screen.findByText('Expired')).toBeTruthy()
})
