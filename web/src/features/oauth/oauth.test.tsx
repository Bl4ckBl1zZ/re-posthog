import { cleanup, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { areasOf, chosenScopes, describeAccess } from './access'
import { browser, readRequest } from './api'
import { oauth } from './mock'

const ADDRESS = '/oauth/authorize?client_id=app_1&response_type=code&state=%7B%22a%22%3A1%7D&code_challenge=x'

afterEach(() => vi.restoreAllMocks())

const watch = () => vi.spyOn(browser, 'leaveTo').mockImplementation(() => undefined)

test('shows where the answer goes and allows only reading unless told otherwise', async () => {
  const leave = watch()
  const { user, world } = renderApp(ADDRESS)
  expect(await screen.findByRole('heading', { level: 1, name: 'Connect Claude?' })).toBeTruthy()
  expect(screen.getByText('https://claude.ai/api/mcp/auth_callback')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Allow' }))
  await waitFor(() => expect(leave).toHaveBeenCalledOnce())
  const [body] = sent(world, 'POST', '/api/oauth/authorize/') as [Record<string, unknown>]
  expect(body).toMatchObject({
    allow: true,
    default_team: 1,
    scopes: ['dashboard:read', 'insight:read', 'project:read', 'user:read'],
    request: { client_id: 'app_1', state: '{"a":1}', code_challenge: 'x' },
  })
  expect(body).not.toHaveProperty('scoped_teams')
  expect(leave.mock.calls[0]?.[0]).toContain('code=secret')
})

test('limits an app to some projects', async () => {
  watch()
  const { user, world } = renderApp(ADDRESS)
  await user.click(await screen.findByRole('combobox', { name: 'Where' }))
  await user.click(await screen.findByRole('option', { name: /Only some projects/ }))
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Allow' }).disabled).toBe(true)
  await user.click(screen.getByRole('checkbox', { name: 'Blog' }))
  await user.click(screen.getByRole('button', { name: 'Allow' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/oauth/authorize/')).toHaveLength(1))
  expect(sent(world, 'POST', '/api/oauth/authorize/')[0]).toMatchObject({ scoped_teams: [3], default_team: 3 })
})

test('tells the app no', async () => {
  const leave = watch()
  const { user } = renderApp(ADDRESS)
  await user.click(await screen.findByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(leave.mock.calls[0]?.[0]).toContain('error=access_denied'))
})

test('sends nobody away from an app that is not known', async () => {
  const leave = watch()
  renderApp('/oauth/authorize?client_id=other&redirect_uri=https%3A%2F%2Fevil.example')
  expect(await screen.findByRole('heading', { level: 1, name: 'This app cannot be connected' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Allow' })).toBeNull()
  expect(leave).not.toHaveBeenCalled()
})

test('warns about an app that vouches for itself, and one that cannot be connected', async () => {
  renderApp(ADDRESS, (world) => void (oauth(world).authorization.app.host = null))
  expect(await screen.findByText(/Nobody has checked this/)).toBeTruthy()
  cleanup()
  renderApp(ADDRESS, (world) => void (oauth(world).authorization.problem = 'It needs PKCE.'))
  expect(await screen.findByText('It needs PKCE.')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Allow' })).toBeNull()
})

test('lists connected apps and ends one', async () => {
  const { user } = renderApp('/project/1/settings/connected-apps')
  const table = await screen.findByRole('table', { name: 'Connected apps' })
  expect(await within(table).findByText('1 project')).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: 'Revoke Claude' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  await user.click(dialog.getByRole('button', { name: 'Revoke access' }))
  expect(await screen.findByText('No apps yet')).toBeTruthy()
})

test('makes scopes of the choices', () => {
  const areas = areasOf(['insight:read', 'insight:write', 'query:read', 'project:read'], ['project:read'])
  expect(areas.map(({ object }) => object)).toEqual(['insight', 'project', 'query'])
  expect(chosenScopes(areas, 'write', {})).toEqual(['insight:write', 'project:read', 'query:read'])
  expect(chosenScopes(areas, 'read', {})).toEqual(['insight:read', 'project:read', 'query:read'])
  expect(chosenScopes(areas, 'custom', { insight: 'none', query: 'write' })).toEqual(['project:read', 'query:read'])
  expect(describeAccess(['insight:write', 'query:read'])).toBe('Change: Insights. Read: Queries')
})

test('gives the app back what it sent', () => {
  expect(readRequest({ client_id: 'a', state: '1e5', other: 'x' })).toEqual({ client_id: 'a', state: '1e5' })
  expect(readRequest({ state: { a: 1 } })).toEqual({ client_id: '', state: '{"a":1}' })
})
