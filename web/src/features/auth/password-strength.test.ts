import { expect, test } from 'vitest'

import { strengthOf } from './password-strength'

const score = (password: string) => strengthOf(password, 8).score

test('nothing typed is no password at all', () => {
  expect(strengthOf('', 8)).toEqual({ score: 0, hint: '' })
})

test('a short one says how long it has to be', () => {
  expect(strengthOf('aB3$x', 8)).toEqual({ score: 1, hint: 'Must be at least 8 characters long' })
})

test('common words, years and rows are weak, however long they are', () => {
  for (const weak of ['password1', 'Welcome2024', '12345678901234', 'aaaaaaaaaaaaaa', 'qwerty123']) expect(score(weak), weak).toBeLessThanOrEqual(2)
  expect(strengthOf('password1', 8).hint).toContain('many people use')
})

test('length counts more than signs', () => {
  expect(score('velvet otter plays the tuba')).toBe(5)
  expect(score('kT9$wq2L')).toBeLessThan(score('velvet otter plays the tuba'))
  expect(strengthOf('velvet otter plays the tuba', 8).hint).toBe('')
})
