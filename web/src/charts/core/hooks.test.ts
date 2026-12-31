import { afterEach, expect, test, vi } from 'vitest'

import { fittingWidth } from './hooks'

afterEach(() => vi.restoreAllMocks())

/** As a browser measures it: only the computed style has the fraction. */
function sized(exact: number, scrollbar = 0): HTMLElement {
  const element = document.createElement('div')
  Object.defineProperties(element, {
    offsetWidth: { value: Math.round(exact) },
    clientWidth: { value: Math.round(exact) - scrollbar },
  })
  vi.spyOn(window, 'getComputedStyle').mockReturnValue({ width: `${exact}px` } as CSSStyleDeclaration)
  return element
}

test('a drawing is never wider than its place, or its scrollbars come and go forever', () => {
  expect(fittingWidth(sized(542.67))).toBe(542)
  expect(fittingWidth(sized(542.67, 15))).toBe(527)
})

test('a width that is whole or was rounded down stays', () => {
  expect(fittingWidth(sized(543))).toBe(543)
  expect(fittingWidth(sized(542.33))).toBe(542)
  expect(fittingWidth(sized(0))).toBe(0)
})

test('without a computed width, that of the element counts', () => {
  const element = sized(600)
  vi.spyOn(window, 'getComputedStyle').mockReturnValue({ width: 'auto' } as CSSStyleDeclaration)
  expect(fittingWidth(element)).toBe(600)
})
