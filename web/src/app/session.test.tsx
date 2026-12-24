import { act, screen, waitFor, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, TEST_CODE, TEST_PASSWORD } from '@/testing/world'

import { takeNext } from './next'

type User = ReturnType<typeof renderApp>['user']

const dialog = () => screen.findByRole('dialog', { name: 'Sign in again' })

async function signInAgain(user: User, email = 'robin@example.com') {
  const box = within(await dialog())
  await user.clear(box.getByLabelText('E-mail'))
  await user.type(box.getByLabelText('E-mail'), email)
  await user.type(box.getByLabelText('Password'), `${TEST_PASSWORD}{Enter}`)
}

test('saving after the session has ended keeps the text and saves after signing in', async () => {
  const { user, world, router } = renderApp('/project/1/settings/account')
  const name = await screen.findByLabelText<HTMLInputElement>('Name')
  await user.type(name, ' Jr')
  world.signedIn = false
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await signInAgain(user)
  await screen.findByText('Your name was saved')
  expect(name.value).toBe('Robin Example Jr')
  expect(world.user.name).toBe('Robin Example Jr')
  expect(router.state.location.pathname).toBe('/project/1/settings/account')
  expect(screen.queryByRole('dialog', { name: /Sign in again|code/ })).toBeNull()
})

test('a query after the session has ended asks over the page, once', async () => {
  const { user, world, client } = renderApp('/project/1/settings/members')
  await screen.findByText('kim@example.com')
  world.signedIn = false
  act(() => void client.invalidateQueries())
  await dialog()
  expect(screen.getAllByRole('dialog')).toHaveLength(1)
  expect(screen.getByText('kim@example.com')).toBeTruthy()
  await user.keyboard('{Escape}')
  await signInAgain(user)
  await waitFor(() => expect(screen.queryByRole('dialog', { name: /Sign in again|code/ })).toBeNull())
  expect(screen.getByText('kim@example.com')).toBeTruthy()
})

test('a live stream after the session has ended goes on after signing in', async () => {
  const { user, world } = renderApp('/project/1/activity/live')
  await waitFor(() => expect(screen.getByText(/events since/).textContent).toMatch(/^4\d/))
  await user.click(screen.getByRole('button', { name: 'Pause' }))
  await user.click(screen.getByRole('button', { name: 'Clear' }))
  world.signedIn = false
  await user.click(screen.getByRole('button', { name: 'Resume' }))
  await signInAgain(user)
  await waitFor(() => expect(screen.getByText(/events since/).textContent).toMatch(/^4\d/))
})

test('signing in again asks for the second factor too', async () => {
  const { user, world } = renderApp('/project/1/settings/account', (start) => {
    start.totp = true
  })
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  world.signedIn = false
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await signInAgain(user)
  const code = await screen.findByLabelText('Code')
  await user.type(code, `${TEST_CODE}{Enter}`)
  await waitFor(() => expect(screen.queryByRole('dialog', { name: /Sign in again|code/ })).toBeNull())
})

test('another person who signs in there gets a fresh start', async () => {
  const assign = vi.spyOn(window.location, 'assign').mockImplementation(() => undefined)
  const { user, world } = renderApp('/project/1/settings/account')
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  world.signedIn = false
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await dialog()
  Object.assign(world.user, { uuid: 'someone-else', email: 'kim@example.com', name: 'Kim' })
  await signInAgain(user, 'kim@example.com')
  await waitFor(() => expect(assign).toHaveBeenCalledWith('/'))
  // What the first person had typed is not saved in the name of the second.
  expect(world.user.name).toBe('Kim')
  expect(sent(world, 'PATCH', '/api/users/@me/')).toHaveLength(1)
  assign.mockRestore()
})

test('an expired second factor starts the sign-in again and says why', async () => {
  const { user, world } = renderApp('/login', (start) => Object.assign(start, { signedIn: false, totp: true }))
  await user.type(await screen.findByLabelText('E-mail'), 'robin@example.com')
  await user.type(screen.getByLabelText('Password'), `${TEST_PASSWORD}{Enter}`)
  const code = await screen.findByLabelText('Code')
  world.waitingForCode = false
  await user.type(code, `${TEST_CODE}{Enter}`)
  expect(await screen.findByText(/took too long/)).toBeTruthy()
  expect(screen.getByLabelText('Password')).toBeTruthy()
})

test('someone who is signed in does not see the sign-in page', async () => {
  const { router } = renderApp('/login?next=/project/1/insights')
  await screen.findByRole('heading', { level: 1, name: 'Insights' })
  expect(router.state.location.pathname).toBe('/project/1/insights')
})

test('an invite for someone else offers to sign out, and comes back after that', async () => {
  const assign = vi.spyOn(window.location, 'assign').mockImplementation(() => undefined)
  const { user } = renderApp('/signup/invite-token')
  expect(await screen.findByText(/for sam@example.com/)).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Join' })).toBeNull()
  await user.click(screen.getByRole('button', { name: /Sign out/ }))
  // The token is not in the address, which servers write down.
  await waitFor(() => expect(assign).toHaveBeenCalledWith('/login'))
  expect(takeNext()).toBe('/signup/invite-token')
  assign.mockRestore()
})

test('a page that comes back from the browser memory loads again', () => {
  const reload = vi.spyOn(window.location, 'reload').mockImplementation(() => undefined)
  renderApp('/login')
  window.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: false }))
  expect(reload).not.toHaveBeenCalled()
  window.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true }))
  expect(reload).toHaveBeenCalled()
  reload.mockRestore()
})

const comeBack = () => act(() => void window.dispatchEvent(new Event('focus')))

test('signing in in another tab is enough', async () => {
  const { user, world } = renderApp('/project/1/settings/account')
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  world.signedIn = false
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await dialog()
  world.signedIn = true
  comeBack()
  await screen.findByText('Your name was saved')
  expect(screen.queryByRole('dialog', { name: 'Sign in again' })).toBeNull()
})

test('another person in another tab is noticed on coming back', async () => {
  const assign = vi.spyOn(window.location, 'assign').mockImplementation(() => undefined)
  const { world } = renderApp('/project/1/settings/account')
  await screen.findByLabelText('Name')
  Object.assign(world.user, { uuid: 'someone-else', name: 'Kim' })
  act(() => void document.dispatchEvent(new Event('visibilitychange', { bubbles: true })))
  await waitFor(() => expect(assign).toHaveBeenCalledWith('/'))
  assign.mockRestore()
})

test('someone who signs out and stays for their edits still sees the page', async () => {
  const assign = vi.spyOn(window.location, 'assign').mockImplementation(() => undefined)
  const { user } = renderApp('/project/1/settings/account')
  await screen.findByLabelText('Name')
  // One in the sidebar and one in the bar of phones.
  await user.click(screen.getAllByRole('button', { name: /Account/ })[0]!)
  await user.click(await screen.findByRole('menuitem', { name: 'Sign out' }))
  await waitFor(() => expect(assign).toHaveBeenCalledWith('/login'))
  expect(document.body.hidden).toBe(false)
  window.dispatchEvent(new Event('pagehide'))
  expect(document.body.hidden).toBe(true)
  assign.mockRestore()
})

test('an error page inside of the navigation has only one main part', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  renderApp('/project/1/settings/project', (world) => {
    world.intercept = ({ path }) => (path === '/api/environments/1/' ? Response.json({ app_urls: null }) : undefined)
  })
  expect(await screen.findByText('This page could not be shown')).toBeTruthy()
  expect(document.querySelectorAll('main')).toHaveLength(1)
})
