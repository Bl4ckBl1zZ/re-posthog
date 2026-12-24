import { afterEach, expect, test } from 'vitest'

import { madeAt } from './create-in'
import { childrenOf, isFixed } from './files-tab'
import { showFolder, openFolders, sidebarTab } from './files-state'
import { FOLDER_KINDS, KINDS } from './kinds'
import { local } from './local'
import { belowProject, inProject, pageInOther } from './place'
import { homePath, readPrefs } from './prefs'
import { productOf } from './products'
import { findRedirect } from './redirects'
import { onlyKind, readTyped, suggest, typedKind } from './search-filter'
import { anchorOf } from './settings-index'

afterEach(() => localStorage.clear())

test.each([
  ['https://x.example/project/12/insights/abc?a=1#b', 'insights/abc?a=1#b'],
  ['/project/1', ''],
  ['dashboard/3', 'dashboard/3'],
])('%s is %s below the project', (href, below) => {
  expect(belowProject(href)).toBe(below)
})

test('something kept without its project opens in the open one', () => {
  expect(inProject(7, 'dashboard/3')).toBe('/project/7/dashboard/3')
  expect(inProject(7, '/project/1/dashboard/3')).toBe('/project/7/dashboard/3')
})

test.each([
  ['/project/1', false, '/project/2'],
  ['/project/1/feature_flags', false, '/project/2/feature_flags'],
  ['/project/1/feature_flags/12', false, '/project/2/feature_flags'],
  ['/project/1/settings/organization', false, '/project/2/settings/organization'],
  ['/project/1/insights/abc', false, '/project/2/insights'],
  // Environments of one project share insights, but not flags.
  ['/project/1/insights/abc', true, '/project/2/insights/abc'],
  ['/project/1/feature_flags/12', true, '/project/2/feature_flags'],
  ['/project/1/person/some-id', false, '/project/2/persons'],
  ['/project/1/replay/playlists/x', false, '/project/2/replay/playlists'],
  ['/project/1/data-management/events', false, '/project/2/data-management/events'],
])('from %s (same project: %s) to %s', (path, isSame, target) => {
  expect(pageInOther(path, 2, isSame)).toBe(target)
})

test('what is typed into the search is taken apart', () => {
  const { text, filter, hasFilter } = readTyped('is:flag -createdBy:me in:"Growth plans" new checkout -old')
  expect(text).toBe('new checkout')
  expect(hasFilter).toBe(true)
  expect(filter).toMatchObject({ entities: 'feature_flag', not_created_by: 'me', folder: 'Growth plans', q: 'new checkout', not_q: 'old' })
  // Not every colon is a filter.
  expect(readTyped('https://example.com')).toMatchObject({ text: 'https://example.com', hasFilter: false })
  // One that is only begun changes nothing yet.
  expect(readTyped('plans is:')).toMatchObject({ text: 'plans', hasFilter: false })
  expect(readTyped('IS:dashboard is:insight').filter.entities).toBe('dashboard,insight')
})

test.each([
  ['Feature flags', 'feature_flag'],
  ['dashboards', 'dashboard'],
  ['people', 'people'],
  ['persons', 'person'],
])('is:"%s" means %s', (typed, type) => expect(typedKind(typed)).toBe(type))

test('the search suggests how to go on', () => {
  expect(suggest('is:dash', [], []).map(({ typed }) => typed)).toEqual(['is:dashboard '])
  expect(suggest('plans in:gro', ['Growth plans', 'Other'], []).map(({ typed }) => typed)).toEqual(['plans in:"Growth plans" '])
  expect(suggest('-createdBy:ki', [], ['Kim Sample']).map(({ typed }) => typed)).toEqual(['-createdBy:"Kim Sample" '])
  expect(suggest('na', [], []).map(({ typed }) => typed)).toEqual(['name:'])
  expect(suggest('checkout', [], [])).toEqual([])
})

test('"See all" keeps the words and changes the kind', () => {
  expect(onlyKind('is:insight plans', 'dashboard')).toBe('is:dashboard plans')
  expect(onlyKind('plans', 'feature_flag')).toBe('is:flag plans')
})

test('every kind has an address of its own, and names that nobody else has', () => {
  const names = KINDS.flatMap(({ type, aliases = [] }) => [type, ...aliases])
  expect(new Set(names).size).toBe(names.length)
  for (const { path, list } of KINDS) {
    expect(path('1', 'x')).not.toMatch(/^\//)
    expect(list('a b')).toMatch(/=a%20b$/)
  }
})

test('the home page of each person', () => {
  const prefs = readPrefs({ settings: { sidebar: { home: 'dashboard' } } as never })
  expect(homePath(prefs, 3)).toBe('dashboard/3')
  // No dashboard is chosen anywhere.
  expect(homePath(prefs, null)).toBe('home')
  expect(homePath(readPrefs(undefined), 3)).toBe('home')
  expect(readPrefs({ settings: { sidebar: 'broken' } as never })).toEqual({ home: 'launchpad', autoStar: false, seen: [] })
})

test('a page belongs to the entry of the sidebar that fits best', () => {
  expect(productOf('dashboard/12?a=1')?.label).toBe('Dashboards')
  expect(productOf('replay/playlists/abc')?.label).toBe('Session replay')
  expect(productOf('data-management/properties')?.label).toBe('Definitions')
  expect(productOf('data-management/variables/new')?.label).toBe('SQL variables')
  expect(productOf('nowhere')).toBeUndefined()
})

test('what was made in a folder is known by the address that opens', () => {
  expect(madeAt('insights/abc', 'insights/new')).toBe('abc')
  expect(madeAt('insights', 'insights/new')).toBeUndefined()
  expect(madeAt('insights/new', 'insights/new')).toBeUndefined()
  expect(madeAt('dashboard/1', 'insights/new')).toBeUndefined()
})

test('folders', () => {
  const paths = ['Growth', 'Growth/Launch', 'Growth/Launch/Old', 'Unfiled', 'Unfiled/Cohorts']
  expect(childrenOf(paths, '')).toEqual(['Growth', 'Unfiled'])
  expect(childrenOf(paths, 'Growth')).toEqual(['Growth/Launch'])
  expect(isFixed('Unfiled')).toBe(true)
  for (const { many } of FOLDER_KINDS) expect(isFixed(`Unfiled/${many}`)).toBe(true)
  expect(isFixed('Unfiled/Mine')).toBe(false)
  showFolder('Growth/Launch')
  expect(openFolders.get()).toEqual(['Growth', 'Growth/Launch'])
  expect(sidebarTab.get()).toBe('files')
})

test('a stored choice that somebody has broken is as if there were none', () => {
  const width = local<number>('test', 200)
  expect(width.get()).toBe(200)
  width.set(300)
  expect(width.get()).toBe(300)
  localStorage.setItem('shell.test', '"wide"')
  expect(width.get()).toBe(200)
  localStorage.setItem('shell.test', '{')
  expect(width.get()).toBe(200)
})

test('an address that is written out wins over one with a star', () => {
  const table = [
    ['settings/user-*', 'settings/account'],
    ['settings/user-notifications', 'settings/notifications'],
  ] as const
  // In a table as given, the first one wins.
  expect(findRedirect('settings/user-notifications', [...table])).toBe('settings/account')
  expect(findRedirect('settings/user-notifications')).toBe('settings/notifications')
  expect(findRedirect('settings/user-details')).toBe('settings/account')
})

test('the address of a setting', () => {
  expect(anchorOf('Time zone')).toBe('time-zone')
  expect(anchorOf('Keep recordings for, in days')).toBe('keep-recordings-for-in-days')
})
