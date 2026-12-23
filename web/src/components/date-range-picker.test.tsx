import { fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import { DateRangePicker } from './date-range-picker'

const start = { date_from: '-7d', date_to: null }

async function open() {
  const onChange = vi.fn()
  const user = userEvent.setup()
  render(<DateRangePicker value={start} onChange={onChange} />)
  await user.click(screen.getByRole('button', { name: 'Date range: Last 7 days' }))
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
  expect(screen.getByRole('button', { name: 'Use rolling range' })).toHaveProperty('disabled', true)
  await user.type(amount, '45{Enter}')
  expect(onChange).toHaveBeenCalledWith({ date_from: '-45d', date_to: null })
})

test('takes fixed dates, but not backwards', async () => {
  const { onChange, user } = await open()
  fireEvent.change(screen.getByLabelText('From'), { target: { value: '2026-12-10' } })
  fireEvent.change(screen.getByLabelText('To'), { target: { value: '2026-12-01' } })
  expect(screen.getByText('This is before the start.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Use fixed dates' })).toHaveProperty('disabled', true)
  fireEvent.change(screen.getByLabelText('To'), { target: { value: '2026-12-20' } })
  await user.click(screen.getByRole('button', { name: 'Use fixed dates' }))
  expect(onChange).toHaveBeenCalledWith({ date_from: '2026-12-10', date_to: '2026-12-20' })
})
