import { onlineManager, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, renderHook, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { useMutation } from '@/api/mutation'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, TEST_PASSWORD } from '@/testing/world'

afterEach(() => onlineManager.setOnline(true))

const KEYS = '/api/personal_api_keys/'

test('two quick clicks make one project', async () => {
  const { user, world } = renderApp('/new-project')
  await user.type(await screen.findByLabelText('Name'), 'Docs')
  const button = screen.getByRole<HTMLButtonElement>('button', { name: 'Create project' })
  act(() => {
    button.click()
    button.click()
  })
  await screen.findByRole('heading', { level: 1, name: 'Which products would you like to use?' })
  expect(world.requests.filter(({ method, path }) => method === 'POST' && path.endsWith('/projects/'))).toHaveLength(1)
})

test('a form can be sent again after an error', async () => {
  const { user, world } = renderApp('/project/1/settings/account')
  await user.type(await screen.findByLabelText('Current password'), 'wrong')
  await user.type(screen.getByLabelText('New password'), 'long enough')
  const save = screen.getByRole('button', { name: 'Change password' })
  await user.click(save)
  await screen.findByText('This is not your current password.')
  await user.clear(screen.getByLabelText('Current password'))
  await user.type(screen.getByLabelText('Current password'), TEST_PASSWORD)
  await user.click(save)
  await screen.findByText('Password changed')
  expect(sent(world, 'PATCH', '/api/users/@me/')).toHaveLength(2)
})

test('the same values can be sent again after an error', async () => {
  const { user, world } = renderApp('/project/1/settings/account')
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  world.intercept = ({ method }) => (method === 'PATCH' ? fail(500, 'error', 'It went wrong.') : undefined)
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('It went wrong.')
  world.intercept = null
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Your name was saved')
})

test('a button that is busy cannot be clicked', async () => {
  const { user, world } = renderApp('/project/1/settings/account')
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  world.intercept = () => new Promise<Response>(() => undefined)
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  const button = screen.getByRole('button', { name: 'Save changes' })
  await waitFor(() => expect(button.getAttribute('aria-busy')).toBe('true'))
  await user.type(screen.getByLabelText('Name'), 'x')
  await user.click(button)
  expect(sent(world, 'PATCH', '/api/users/@me/')).toHaveLength(1)
})

test.each([
  [403, 1],
  [429, 1],
  [500, 1],
  [502, 3],
])('a query that gets %i is sent %i times', async (status, times) => {
  vi.useFakeTimers({ shouldAdvanceTime: true, advanceTimeDelta: 200 })
  try {
    const { world } = renderApp('/project/1/settings/api-keys', (start) => {
      start.intercept = ({ path }) => (path === KEYS ? fail(status, 'error', 'It went wrong.') : undefined)
    })
    await screen.findByText('It went wrong.', undefined, { timeout: 9000 })
    expect(world.requests.filter(({ path }) => path === KEYS)).toHaveLength(times)
  } finally {
    vi.useRealTimers()
  }
})

test('without a connection it says so, and nothing is sent later', async () => {
  const { user, world } = renderApp('/project/1/settings/api-keys')
  await screen.findByText('Nightly export')
  act(() => onlineManager.setOnline(false))
  vi.stubGlobal('fetch', () => Promise.reject(new TypeError('Failed to fetch')))
  await user.click(screen.getByRole('button', { name: 'Create personal API key' }))
  await user.type(await screen.findByLabelText('Label'), 'Offline')
  await user.click(screen.getByRole('combobox', { name: 'Preset' }))
  await user.click(await screen.findByRole('option', { name: 'Performing analytics queries' }))
  await user.click(screen.getByRole('button', { name: 'Create key' }))
  expect(await screen.findByText(/cannot be reached/)).toBeTruthy()
  expect(sent(world, 'POST', KEYS)).toEqual([])
})

test('a list that cannot be loaded again stays, and says that it is old', async () => {
  const { world, client, user } = renderApp('/project/1/settings/api-keys')
  await screen.findByText('Nightly export')
  world.intercept = ({ path }) => (path === KEYS ? fail(500, 'error', 'It went wrong.') : undefined)
  await act(() => client.invalidateQueries())
  expect(await screen.findByText(/It went wrong/)).toBeTruthy()
  expect(screen.getByText('Nightly export')).toBeTruthy()
  world.intercept = null
  await user.click(screen.getByRole('button', { name: 'Try again' }))
  await waitFor(() => expect(screen.queryByText(/It went wrong/)).toBeNull())
})

test('two files are two uploads, and the same one twice is one', async () => {
  const upload = vi.fn<(file: File) => Promise<void>>(() => new Promise(() => undefined))
  const client = new QueryClient()
  const { result } = renderHook(() => useMutation({ mutationFn: upload }), {
    wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
  })
  const [one, two] = [new File(['1'], 'a'), new File(['2'], 'a')]
  act(() => [one, one, two].forEach((file) => result.current.mutate(file)))
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2))
})
