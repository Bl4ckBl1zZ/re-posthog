import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import { Combobox } from './combobox'

test('a letter on the closed box chooses nothing', async () => {
  const onChange = vi.fn()
  const options = ['booking completed', 'booking started'].map((value) => ({ value, label: value }))
  render(<Combobox aria-label="Event" options={options} value={null} onChange={onChange} />)
  await userEvent.tab()
  await userEvent.keyboard('b')
  // The box waits for more letters before it takes one.
  await new Promise((resolve) => setTimeout(resolve, 900))
  expect(onChange).not.toHaveBeenCalled()
  await userEvent.keyboard('{Enter}')
  await userEvent.click(await screen.findByRole('option', { name: 'booking started' }))
  expect(onChange).toHaveBeenCalledWith('booking started', options[1])
})
