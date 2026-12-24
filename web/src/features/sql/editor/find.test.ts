import { expect, test } from 'vitest'

import { matchesIn, replacementFor, type Search } from './find'

const search = (text: string, more: Partial<Search> = {}): Search => ({ text, replacement: '', matchCase: false, wholeWord: false, isPattern: false, ...more })
const count = (text: string, one: Search) => matchesIn(text, one).length

test('finds text, words and patterns', () => {
  const sql = 'SELECT event, Event, $event_name FROM events'
  expect(count(sql, search('event'))).toBe(4)
  expect(count(sql, search('event', { matchCase: true }))).toBe(3)
  expect(count(sql, search('event', { wholeWord: true }))).toBe(2)
  expect(count(sql, search('e.e', { isPattern: true, matchCase: true }))).toBe(3)
  expect(count('a.b', search('.'))).toBe(1)
  // Not finished yet, or without letters.
  expect(count(sql, search('(', { isPattern: true }))).toBe(0)
  expect(count(sql, search('x*', { isPattern: true }))).toBe(0)
  expect(count(sql, search(''))).toBe(0)
})

test('a replacement can have the groups of a pattern', () => {
  expect(replacementFor('a1', search('([a-z])(\\d)', { isPattern: true, replacement: '$2$1' }))).toBe('1a')
  expect(replacementFor('a1', search('a1', { replacement: '$2' }))).toBe('$2')
})
