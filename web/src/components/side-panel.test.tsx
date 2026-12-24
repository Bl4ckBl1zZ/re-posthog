import { fireEvent, screen } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderWithData } from '@/testing/render'

import { SidePanel } from './side-panel'

test('its width is changed by keys as well, stays so, and goes back by a double click', async () => {
  const { user } = renderWithData(
    <SidePanel open onClose={() => undefined} title="Person">
      Facts
    </SidePanel>,
  )
  const edge = await screen.findByRole('separator', { name: 'Width of the panel' })
  expect(edge.getAttribute('aria-valuenow')).toBe('448')
  edge.focus()
  await user.keyboard('{ArrowLeft}')
  expect(edge.getAttribute('aria-valuenow')).toBe('480')
  expect(localStorage.getItem('side-panel:md')).toBe('480')
  fireEvent.doubleClick(edge)
  expect(edge.getAttribute('aria-valuenow')).toBe('448')
})
