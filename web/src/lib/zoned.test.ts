import { expect, test } from 'vitest'

import { fromLocalInput, toLocalInput } from './zoned'

test.each([
  ['2026-12-22T14:03', 'Europe/Berlin', '2026-12-22T13:03:00.000Z'],
  ['2026-07-01T00:30', 'Europe/Berlin', '2026-06-30T22:30:00.000Z'],
  // Just after the clocks change.
  ['2026-03-29T03:30', 'Europe/Berlin', '2026-03-29T01:30:00.000Z'],
  ['2026-03-29T01:30', 'Europe/Berlin', '2026-03-29T00:30:00.000Z'],
  ['2026-01-01T05:15', 'Asia/Kolkata', '2025-12-31T23:45:00.000Z'],
  ['2026-11-01T12:00', 'America/New_York', '2026-11-01T17:00:00.000Z'],
])('%s in %s', (local, zone, utc) => {
  expect(fromLocalInput(local, zone).toISOString()).toBe(utc)
  expect(toLocalInput(utc, zone)).toBe(local)
})
