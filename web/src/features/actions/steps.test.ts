import { expect, test } from 'vitest'

import { type ActionStep, describeStep } from './api'
import { filtersOf, screenOf, typeOf, withField, withFilters, withScreen, withType } from './steps'

const plan = { type: 'event' as const, key: 'plan', operator: 'exact' as const, value: ['pro'] }

test('another type keeps the filters, and drops what is no longer to be seen', () => {
  const click: ActionStep = { event: '$autocapture', text: 'Buy', selector: 'a', url: '/shop', url_matching: 'regex', properties: [plan] }
  expect(withType(click, '$pageview')).toEqual({ event: '$pageview', url: '/shop', url_matching: 'regex', properties: [plan] })
  expect(withType(click, '$screen')).toEqual({ event: '$screen', properties: [plan] })
  expect(withType(click, 'event')).toEqual({ event: null, properties: [plan] })
  expect(typeOf({ event: 'signed up' })).toBe('event')
  expect(typeOf({ event: null })).toBe('event')
})

test('the name of a screen is a filter with a field of its own', () => {
  const start: ActionStep = { event: '$screen', properties: [plan] }
  expect(screenOf(start)).toEqual({ names: [], matching: 'icontains' })
  const named = withScreen(start, ['Home', 'Settings'], 'exact')
  expect(screenOf(named)).toEqual({ names: ['Home', 'Settings'], matching: 'exact' })
  expect(filtersOf(named)).toEqual([plan])
  expect(screenOf(withFilters(named, []))).toEqual({ names: ['Home', 'Settings'], matching: 'exact' })
  expect(withScreen(named, ['Home'], 'regex').properties).toContainEqual({ type: 'event', key: '$screen_name', operator: 'regex', value: 'Home' })
  expect(withScreen(named, [''], 'icontains').properties).toEqual([plan])
  expect(withType(named, '$pageview').properties).toEqual([plan])
})

test('an empty box does not matter', () => {
  expect(withField({ event: '$autocapture', text: 'Buy' }, 'text', '')).toEqual({ event: '$autocapture' })
})

test('says in a line what a match group is', () => {
  expect(describeStep({})).toBe('Any event')
  expect(describeStep({ event: 'signed up', properties: [plan] })).toBe('signed up where 1 filter')
  expect(describeStep({ event: 'opened', url: '/a', text: 'Go', text_matching: 'contains' })).toBe('opened where text contains "Go" and URL contains "/a"')
})
