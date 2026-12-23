import { screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'

vi.mock('./sign-in-again', () => {
  throw new Error('Failed to fetch dynamically imported module')
})

test('the page and its edits stay when the dialog for signing in cannot be loaded', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  const user = userEvent.setup()
  const { world } = renderApp('/project/1/settings/account')
  const name = await screen.findByLabelText<HTMLInputElement>('Name')
  await user.type(name, ' Jr')
  world.signedIn = false
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  expect(await screen.findByRole('link', { name: 'Sign in in another tab' })).toBeTruthy()
  expect(screen.getByLabelText<HTMLInputElement>('Name').value).toBe('Robin Example Jr')
})
