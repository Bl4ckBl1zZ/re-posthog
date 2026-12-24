import { afterEach, expect, test, vi } from 'vitest'

import { readAddress, writeAddress } from './address'

afterEach(() => window.history.replaceState(null, '', '/'))

test('line breaks of a link are there although the router takes them away', async () => {
  const q = 'SELECT 1 -- one\nFROM events'
  window.history.replaceState(null, '', `/project/1/sql#${writeAddress({ q })}`)
  vi.resetModules()
  const { takeArrival } = await import('./arrival')
  window.history.replaceState(null, '', '/project/1/sql#q=other')
  expect(takeArrival('/project/2/sql')).toBeNull()
  expect(readAddress(takeArrival('/project/1/sql') ?? '')).toEqual({ q })
  // Another link to the same page later on is not this one.
  expect(takeArrival('/project/1/sql')).toBeNull()
})
