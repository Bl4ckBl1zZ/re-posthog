import { expect, test } from 'vitest'

import { around, atStart, formOf, nextItem } from './text-format'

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

test('the form of a text, with the places of its signs', () => {
  const text = '## Our **big** goal\n- see [here](https://a.example)\n---\n2. `x*y*`'
  const { lines, parts } = formOf(text)
  const cut = ([from, to]: readonly [number, number]) => text.slice(from, to)
  expect(lines.map(({ style, level, sign }) => [style, level, cut(sign)])).toEqual([
    ['heading', 2, '## '],
    ['bullet', 0, '-'],
    ['rule', 0, '---'],
    ['number', 0, '2.'],
  ])
  expect(parts.map(({ from, to, style, signs }) => [style, text.slice(from, to), signs.map(cut)])).toEqual([
    ['bold', '**big**', ['**', '**']],
    ['link', '[here](https://a.example)', ['[', '](https://a.example)']],
    // Nothing in code has a form of its own.
    ['code', '`x*y*`', ['`', '`']],
  ])
})

test('Enter goes on with a list, and ends it on an empty line', () => {
  expect(nextItem('- one')).toEqual({ insert: '\n- ' })
  expect(nextItem('  9. nine')).toEqual({ insert: '\n  10. ' })
  expect(nextItem('- ')).toBe('end')
  expect(nextItem('plain')).toBeNull()
})
