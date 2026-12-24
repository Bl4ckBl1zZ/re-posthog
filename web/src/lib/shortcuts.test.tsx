import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import { ShortcutHelp } from '@/components/shortcut-help'

import { showKeys, useShortcut } from './shortcuts'

function Keys({ keys, label = 'Do it', run, enabled = true }: { keys: string; label?: string; run: () => void; enabled?: boolean }) {
  useShortcut(keys, label, run, { enabled })
  return null
}

test.each([
  ['r', 'r'],
  ['shift+r', '{Shift>}R{/Shift}'],
  ['mod+n', '{Control>}n{/Control}'],
  ['/', '/'],
  ['g then d', 'gd'],
  ['s then q then l', 'sql'],
  // A wrong start does not spoil what follows.
  ['s then q then l', 'ssql'],
])('%s runs once', async (keys, typed) => {
  const run = vi.fn()
  const user = userEvent.setup()
  render(<Keys keys={keys} run={run} />)
  await user.keyboard(typed)
  expect(run).toHaveBeenCalledOnce()
})

test('stays quiet for other keys, while someone types, and when it is off', async () => {
  const run = vi.fn()
  const user = userEvent.setup()
  const { rerender } = render(
    <>
      <input aria-label="Name" />
      <Keys keys="r" run={run} />
    </>,
  )
  await user.keyboard('{Shift>}R{/Shift}{Control>}r{/Control}x')
  await user.type(screen.getByRole('textbox'), 'r')
  expect(run).not.toHaveBeenCalled()
  rerender(<Keys keys="r" run={run} enabled={false} />)
  await user.keyboard('r')
  expect(run).not.toHaveBeenCalled()
})

test('a line of keys stops where it leads nowhere, and lines can begin alike', async () => {
  const [list, open] = [vi.fn(), vi.fn()]
  const user = userEvent.setup()
  render(
    <>
      <Keys keys="s then q then l" run={list} />
      <Keys keys="s then o" run={open} />
    </>,
  )
  await user.keyboard('sqxl')
  expect(list).not.toHaveBeenCalled()
  await user.keyboard('sqso')
  expect(open).toHaveBeenCalledOnce()
  await user.keyboard('sql')
  expect(list).toHaveBeenCalledOnce()
})

test('the innermost one of two with the same keys runs', async () => {
  const [outer, inner] = [vi.fn(), vi.fn()]
  const user = userEvent.setup()
  render(
    <>
      <Keys keys="e" run={outer} />
      <Keys keys="e" run={inner} />
    </>,
  )
  await user.keyboard('e')
  expect(inner).toHaveBeenCalledOnce()
  expect(outer).not.toHaveBeenCalled()
})

test('a question mark lists all of them, and none runs behind the list', async () => {
  const run = vi.fn()
  const user = userEvent.setup()
  render(
    <>
      <Keys keys="g then d" label="Go to the dashboards" run={run} />
      <ShortcutHelp />
    </>,
  )
  await user.keyboard('?')
  expect(await screen.findByRole('dialog', { name: 'Keyboard shortcuts' })).toBeTruthy()
  expect(screen.getByText('Go to the dashboards')).toBeTruthy()
  await user.keyboard('gd')
  expect(run).not.toHaveBeenCalled()
})

test('names the keys as they stand on the keyboard', () => {
  expect(showKeys('mod+n')).toEqual([['Ctrl', 'N']])
  expect(showKeys('g then d')).toEqual([['G'], ['D']])
  expect(showKeys('s then q then l')).toEqual([['S'], ['Q'], ['L']])
  expect(showKeys('Escape')).toEqual([['Esc']])
})
