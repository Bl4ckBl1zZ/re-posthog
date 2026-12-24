import { expect, test } from 'vitest'

import { describeEvent, describeProperty, eventLabel, examplesOf, fitsSearch, hiddenEventNames, hiddenPropertyNames, propertyLabel } from './labels'

test.each([
  ['$pageview', 'Pageview'],
  ['$create_alias', 'Alias'],
  // What people named themselves stays as it is.
  ['order placed', 'order placed'],
  ['toString', 'toString'],
])('the event %s reads %s', (name, label) => {
  expect(eventLabel(name)).toBe(label)
})

test.each([
  ['$browser', undefined, 'Browser'],
  ['$current_url', 'event', 'Current URL'],
  ['$current_url', 'person', 'Latest current URL'],
  ['plan', 'person', 'plan'],
  ['$feature/dark-mode', 'feature', 'dark-mode'],
  ['industry', 'group', 'industry'],
  ['constructor', 'event', 'constructor'],
])('the property %s of kind %s reads %s', (name, kind, label) => {
  expect(propertyLabel(name, kind)).toBe(label)
})

test('explains what the libraries send, and nothing else', () => {
  expect(describeEvent('$pageview')).toMatch(/opened a page/)
  expect(describeEvent('order placed')).toBeUndefined()
  expect(describeProperty('$browser')).toBeTruthy()
  expect(describeProperty('plan')).toBeUndefined()
  expect(examplesOf('$browser')).toContain('Chrome')
  expect(examplesOf('toString')).toEqual([])
})

test('a search fits the raw and the readable name, word by word', () => {
  expect(fitsSearch('url current', 'Current URL', '$current_url')).toBe(true)
  expect(fitsSearch('', 'Current URL')).toBe(true)
  expect(fitsSearch('current host', 'Current URL')).toBe(false)
  // The server finds these only by their raw names.
  expect(hiddenEventNames('alias')).not.toContain('$create_alias')
  expect(hiddenEventNames('clipboard')).toEqual(['$copy_autocapture'])
  expect(hiddenPropertyNames('city name')).not.toContain('$geoip_city_name')
  expect(hiddenPropertyNames('exception message')).toEqual(['$exception_values'])
  expect(hiddenPropertyNames(' ')).toEqual([])
})
