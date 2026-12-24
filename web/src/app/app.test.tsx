import { screen, waitFor } from '@testing-library/react'
import { expect, test } from 'vitest'

import { safeNext } from '@/features/auth/routes'
import { starting } from '@/features/settings/mock'
import { renderApp } from '@/testing/render'
import { setLevel, TEST_PASSWORD } from '@/testing/world'

const heading = (name: string) => screen.findByRole('heading', { level: 1, name })

test('opens the project used last', async () => {
  const { router } = renderApp('/')
  await heading('Home')
  expect(router.state.location.pathname).toBe('/project/1/home')
})

test('a project without events starts with the first steps, on the whole screen', async () => {
  const { router } = renderApp('/project/2')
  await heading('Which products would you like to use?')
  expect(router.state.location.pathname).toBe('/project/2/onboarding')
  expect(screen.queryByRole('navigation', { name: 'Main' })).toBeNull()
  // There is a way to another project.
  expect(screen.getAllByRole('button', { name: /Change project/ })).toHaveLength(1)
})

test('members, who cannot take the first steps, see how to send events', async () => {
  const { router } = renderApp('/project/2', (world) => setLevel(world, 1))
  await heading('Settings - General')
  expect(router.state.location.pathname).toBe('/project/2/settings/install')
})

test('first steps that were skipped do not come again', async () => {
  const { router } = renderApp('/project/2', (world) => {
    starting(world).environment = { settings: { onboarding_done: true } }
  })
  await heading('Home')
  expect(router.state.location.pathname).toBe('/project/2/home')
  // What is left is in the sidebar.
  expect(await screen.findByRole('button', { name: /^Quick start/ })).toBeTruthy()
})

test('a server without accounts asks to be set up', async () => {
  const { router } = renderApp('/', (world) => {
    world.signedIn = false
    world.preflight.initiated = false
  })
  await heading('Set up this server')
  expect(router.state.location.pathname).toBe('/setup')
})

test('signing in forgets everything of the person before', async () => {
  const { user, router } = renderApp('/project/1/insights?a=b', (world) => {
    world.signedIn = false
  })
  await heading('Sign in')
  await user.type(screen.getByLabelText('E-mail'), 'robin@example.com')
  await user.type(screen.getByLabelText('Password'), `${TEST_PASSWORD}{Enter}`)
  await heading('Insights')
  expect(router.state.location.href).toBe('/project/1/insights?a=b')
})

test('a project of someone else is not found', async () => {
  renderApp('/project/999/insights')
  expect(await screen.findByText('Page not found')).toBeTruthy()
})

test('remembers the project that was opened', async () => {
  const { world } = renderApp('/project/7/insights')
  await heading('Insights')
  await waitFor(() => expect(world.teamId).toBe(7))
  expect(world.organizationId).toBe(world.organizations[1]?.id)
})

test.each([
  ['/project/1?a=1#b', '/project/1?a=1#b'],
  ['//evil.example', undefined],
  ['/\\evil.example', undefined],
  ['/.//evil.example', undefined],
  ['/\t/evil.example', undefined],
  ['https://evil.example', undefined],
  ['javascript:alert(1)', undefined],
  [undefined, undefined],
])('after signing in, %s leads to %s', (value, result) => {
  expect(safeNext(value)).toBe(result)
})
