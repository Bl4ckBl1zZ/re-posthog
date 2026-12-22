import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { App } from './app'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

test('shows the server version', async () => {
  vi.stubGlobal('fetch', () => Promise.resolve(Response.json({ version: '9.9.9', web_version: 'x' })))
  render(<App />)
  expect(await screen.findByText('Server version 9.9.9')).toBeTruthy()
})
