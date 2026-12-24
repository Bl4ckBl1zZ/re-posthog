import { fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import type { DateRange } from '@/lib/date-range'

import { DateRangePicker } from './date-range-picker'

const start = { date_from: '-7d', date_to: null }

async function open(value: DateRange = start, withExact = false) {
  const onChange = vi.fn()
  const user = userEvent.setup()
  render(<DateRangePicker value={value} onChange={onChange} withExact={withExact} />)
  await user.click(screen.getByRole('button', { name: /^Date range: / }))
  return { onChange, user }
}

test('picks a preset and closes', async () => {
  const { onChange, user } = await open()
  expect(screen.getByRole('button', { name: 'Last 7 days' }).getAttribute('aria-pressed')).toBe('true')
  await user.click(screen.getByRole('button', { name: 'Last month' }))
  expect(onChange).toHaveBeenCalledWith({ date_from: '-1mStart', date_to: '-1mEnd' })
})

test('takes any rolling range', async () => {
  const { onChange, user } = await open()
  const amount = screen.getByRole('textbox', { name: 'Amount' })
  await user.clear(amount)
  expect(screen.getByRole('button', { name: 'In the last' })).toHaveProperty('disabled', true)
  await user.type(amount, '45{Enter}')
  expect(onChange).toHaveBeenCalledWith({ date_from: '-45d', date_to: null })
})

test('takes fixed dates, but not backwards', async () => {
  const { onChange, user } = await open()
  await user.click(screen.getByRole('button', { name: 'Custom fixed date range…' }))
  fireEvent.change(screen.getByLabelText('From'), { target: { value: '2026-12-10' } })
  fireEvent.change(screen.getByLabelText('To'), { target: { value: '2026-12-01' } })
  expect(screen.getByText('This is before the start.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Apply' })).toHaveProperty('disabled', true)
  fireEvent.change(screen.getByLabelText('To'), { target: { value: '2026-12-20' } })
  await user.click(screen.getByRole('button', { name: 'Apply' }))
  expect(onChange).toHaveBeenCalledWith({ date_from: '2026-12-10', date_to: '2026-12-20' })
})

test('two clicks in the calendar are a range, in either order', async () => {
  const { onChange, user } = await open({ date_from: '2026-12-01', date_to: '2026-12-02' })
  await user.click(screen.getByRole('button', { name: 'Custom fixed date range…' }))
  await user.click(screen.getByRole('button', { name: '20 Dec 2026' }))
  await user.click(screen.getByRole('button', { name: '10 Dec 2026' }))
  await user.click(screen.getByRole('button', { name: 'Apply' }))
  expect(onChange).toHaveBeenCalledWith({ date_from: '2026-12-10', date_to: '2026-12-20' })
})

test('takes the time of day, and says that the range is exact where a query knows it', async () => {
  const { onChange, user } = await open({ date_from: '2026-12-01', date_to: '2026-12-02' }, true)
  await user.click(screen.getByRole('button', { name: 'Custom fixed date range…' }))
  await user.click(screen.getByRole('switch', { name: 'Include time?' }))
  fireEvent.change(screen.getByLabelText('Start time'), { target: { value: '08:30' } })
  fireEvent.change(screen.getByLabelText('End time'), { target: { value: '17:00' } })
  await user.click(screen.getByRole('button', { name: 'Apply' }))
  expect(onChange).toHaveBeenCalledWith({ date_from: '2026-12-01T08:30:00', date_to: '2026-12-02T17:00:00', explicitDate: true })
})

test('from a day until now, and the exact range as a switch of its own', async () => {
  const { onChange, user } = await open({ date_from: '2026-12-01', date_to: null }, true)
  await user.click(screen.getByRole('switch', { name: 'Exact time range' }))
  expect(onChange).toHaveBeenLastCalledWith({ date_from: '2026-12-01', date_to: null, explicitDate: true })
  await user.click(screen.getByRole('button', { name: 'From custom date until now…' }))
  await user.click(screen.getByRole('button', { name: '5 Dec 2026' }))
  await user.click(screen.getByRole('button', { name: 'Apply' }))
  expect(onChange).toHaveBeenLastCalledWith({ date_from: '2026-12-05', date_to: null, explicitDate: false })
})
