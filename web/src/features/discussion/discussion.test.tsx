import { render, screen } from '@testing-library/react'
import { expect, test } from 'vitest'

import type { Activity } from './api'
import { diffLines, foldDiff } from './diff'
import { KIM } from './mock'
import { changesOf, describeActivity, itemLink, shortValue, toSentence } from './sentences'
import { CommentText, findMention, mentionedIn } from './text'

test('sentences about changes', () => {
  const entry = (fields: Partial<Activity>) => ({ scope: 'FeatureFlag', activity: 'updated', detail: {}, ...fields })
  expect(describeActivity(entry({ detail: { name: 'new', changes: [{ field: 'is_active', before: false, after: true }] } }))).toBe(
    'Changed is active from off to on on feature flag “new”',
  )
  // Older entries have only the names of the fields.
  expect(describeActivity(entry({ scope: 'Team', detail: { fields: ['timezone', 'app_urls'] } }))).toBe('Changed timezone, app urls on project settings')
  expect(describeActivity(entry({ scope: 'HogFunction', activity: 'created', detail: { name: 'Orders' } }))).toBe('Created destination “Orders”')
  expect(describeActivity(entry({ scope: 'BatchExport', activity: 'deleted', detail: { name: 'Nightly' } }))).toBe('Deleted batch export “Nightly”')
  expect(describeActivity(entry({ scope: 'NewThing', activity: 'made_public' }))).toBe('Made public new thing')
  expect(toSentence(entry({ activity: 'commented' })).verb).toBe('commented on')
  expect(shortValue({ a: 1 })).toBeUndefined()
  expect(shortValue('x'.repeat(61))).toBeUndefined()
  expect(shortValue([])).toBe('nothing')
  expect(changesOf({ changes: [{ field: 'a' }, { field: 'b', after: 1 }, 3], fields: ['a', 'c'] })).toEqual([
    { field: 'a', hasValues: false },
    { field: 'b', hasValues: true, before: null, after: 1 },
    { field: 'c', hasValues: false },
  ])
})

test('each thing with a page has a link, until it is deleted', () => {
  const link = (scope: string, item_id: string, activity = 'updated') => itemLink({ scope, item_id, activity, team_id: 3 }, 1)
  expect(link('HogFunction', 'x1')).toMatchObject({ to: '/project/$teamId/destinations/$destinationId', params: { teamId: 3, destinationId: 'x1' } })
  expect(link('BatchExport', 'x2')).toMatchObject({ to: '/project/$teamId/batch_exports/$exportId', params: { exportId: 'x2' } })
  expect(link('Dashboard', 'not a number')).toBeUndefined()
  expect(link('Insight', 'abc', 'deleted')).toBeUndefined()
  expect(link('Annotation', '1')).toBeUndefined()
})

test('the lines that changed, without long runs that did not', () => {
  expect(diffLines('a\nb\nc', 'a\nx\nc').map(({ kind, text }) => `${kind} ${text}`)).toEqual(['same a', 'removed b', 'added x', 'same c'])
  const many = Array.from({ length: 20 }, (_, index) => String(index))
  const parts = foldDiff(diffLines(many.join('\n'), many.with(10, 'new').join('\n')))
  expect(parts[0]).toEqual({ kind: 'hidden', count: 7 })
  expect(parts.at(-1)).toEqual({ kind: 'hidden', count: 6 })
  expect(parts).toHaveLength(10)
  // So long that a table for it would fill the memory.
  expect(diffLines(Array.from({ length: 5000 }, () => 'a').join('\n'), 'a')).toHaveLength(5001)
})

test('names in a text', () => {
  expect(findMention('Hi @ki', 6)).toEqual({ start: 3, search: 'ki' })
  expect(findMention('mail@ki', 7)).toBeNull()
  expect(findMention('@Kim Sample is not here', 23)).toBeNull()
  expect(mentionedIn('@Kim Sample look', [KIM])).toEqual(['u2'])
  expect(mentionedIn('look', [KIM])).toEqual([])
})

test('a comment is never read as HTML', () => {
  render(<CommentText text={'<img src=x> see https://a.example/b). `x<y` **now** @Kim Sample'} mentions={[KIM]} />)
  expect(screen.queryByRole('img')).toBeNull()
  const link = screen.getByRole('link')
  expect(link.getAttribute('href')).toBe('https://a.example/b')
  expect(link.getAttribute('rel')).toContain('noopener')
  expect(screen.getByText('x<y').tagName).toBe('CODE')
  expect(screen.getByText('now').tagName).toBe('STRONG')
  expect(screen.getByText('@Kim Sample').className).toContain('accent')
})
