import { expect, test } from 'vitest'

import { readAddress, writeAddress } from './address'

test('an address has all that is needed to open the query again', () => {
  const address = { q: "SELECT '100%' AS a, b&c # d = e + 1\nFROM t", insight: 'abc', output_tab: 'visualization' as const, filters: { filterTestAccounts: true } }
  expect(readAddress(`#${writeAddress(address)}`)).toEqual(address)
  expect(writeAddress({ q: '', output_tab: 'results', filters: {} })).toBe('')
})

test('addresses that others write', () => {
  expect(readAddress('#q=SELECT%201&output_tab=results')).toEqual({ q: 'SELECT 1' })
  expect(readAddress("#q=a LIKE '%x%'")).toEqual({ q: "a LIKE '%x%'" })
  expect(readAddress('#filters=[1]&x')).toEqual({})
  expect(readAddress('')).toEqual({})
})

test('a text that is too long is not in it', () => {
  expect(writeAddress({ q: 'a'.repeat(40_000), insight: 'abc' })).toBe('insight=abc')
})
