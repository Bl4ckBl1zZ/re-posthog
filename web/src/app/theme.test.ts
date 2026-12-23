import { beforeEach, expect, test } from 'vitest'

import { adoptTheme } from './theme'

const shown = () => document.documentElement.dataset.theme

beforeEach(() => {
  localStorage.clear()
  delete document.documentElement.dataset.theme
})

test('the theme from elsewhere counts until there is a choice in this browser', () => {
  adoptTheme(undefined)
  adoptTheme('system')
  adoptTheme('neon')
  expect(shown()).toBeUndefined()
  expect(localStorage.getItem('theme')).toBeNull()

  adoptTheme('dark')
  expect(shown()).toBe('dark')
  adoptTheme('light')
  expect(shown()).toBe('dark')
})

test('the choice of the system here is a choice', () => {
  localStorage.setItem('theme', 'system')
  adoptTheme('dark')
  expect(shown()).toBeUndefined()
})
