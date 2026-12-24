import { expect, test } from 'vitest'

import { describeDates } from './dates-picker'

test('dates are named with their time, if they have one', () => {
  expect(describeDates({ date_from: '-7d' })).toBe('Last 7 days')
  expect(describeDates({ date_from: '2026-12-18', date_to: '2026-12-20' })).toBe('18 Dec 2026 – 20 Dec 2026')
  expect(describeDates({ date_from: '2026-12-18 09:00:00', date_to: '2026-12-18 11:59:59' })).toBe('18 Dec 2026 09:00–11:59')
  expect(describeDates({ date_from: '2026-12-18 09:00:00', date_to: '2026-12-20 11:59:59' })).toBe('18 Dec 2026 09:00 – 20 Dec 2026 11:59')
  expect(describeDates({ date_from: '2026-12-18 09:00:00' })).toBe('Since 18 Dec 2026 09:00')
})
