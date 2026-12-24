import { expect, test } from 'vitest'

import { around, atStart } from './text-dialog'

test('signs go around what is selected, and away again', () => {
  const bold = around({ text: 'our goals', from: 4, to: 9 }, '**', 'bold')
  expect(bold).toEqual({ text: 'our **goals**', from: 6, to: 11 })
  expect(around(bold, '**', 'bold')).toEqual({ text: 'our goals', from: 4, to: 9 })
  expect(around({ text: '', from: 0, to: 0 }, '*', 'italic').text).toBe('*italic*')
})

test('lines become a list or a heading, and lose the mark they had', () => {
  expect(atStart({ text: 'one\ntwo', from: 0, to: 7 }, (index) => `${index + 1}. `).text).toBe('1. one\n2. two')
  expect(atStart({ text: '# one', from: 3, to: 3 }, () => '## ').text).toBe('## one')
  expect(atStart({ text: '- one\n- two', from: 0, to: 11 }, () => '- ').text).toBe('one\ntwo')
})
