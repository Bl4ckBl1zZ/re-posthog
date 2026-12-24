import { render, screen } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { ChartIcons, PieChart, RetentionTable } from '@/charts'
import { breakdownIcons } from '@/features/insights/breakdown-icons'
import { watchSight } from '@/testing/in-sight'

import type { PropertyFilter } from './property-filter/filter'
import { filterIcon } from './property-filter/filter-icon'
import { ValueIcon, WithIcon } from './value-icon'
import { flagFile, iconKindOf, logoFile, logoOf } from './value-icons'

test('each country has a flag, by its letters or its name', () => {
  for (const [value, file] of [['FI', 'fi'], ['de', 'de'], ['Germany', 'de'], ['United States', 'us'], ['GB', 'gb']] as const) {
    expect(flagFile(value)).toMatch(new RegExp(`/${file}\\.svg`))
  }
  for (const value of ['', 'XX', '??', 'Nowhere']) expect(flagFile(value)).toBeUndefined()
})

test.each([
  ['browser', 'Chrome', 'chrome'],
  ['browser', 'Chrome iOS', 'chrome'],
  ['browser', 'Mobile Safari', 'safari'],
  ['browser', 'Microsoft Edge', 'edge'],
  ['browser', 'Firefox iOS', 'firefox'],
  ['browser', 'Samsung Internet', 'samsung-internet'],
  ['browser', 'Opera Mini', 'opera-mini'],
  ['browser', 'Opera', 'opera'],
  ['browser', 'Internet Explorer Mobile', 'internet-explorer'],
  ['browser', 'Android Mobile', 'android'],
  ['browser', 'Facebook Mobile', 'facebook'],
  ['browser', 'UC Browser', 'uc'],
  ['system', 'Mac OS X', 'apple'],
  ['system', 'iOS', 'apple'],
  ['system', 'Windows', 'windows'],
  ['system', 'Chrome OS', 'chrome'],
  ['system', 'Ubuntu', 'ubuntu'],
  ['system', 'Linux', 'linux'],
  ['app', 'Instagram', 'instagram'],
  ['app', 'X', 'twitter'],
] as const)('%s %s has the logo %s', (kind, value, logo) => {
  expect(logoOf(kind, value)).toBe(logo)
  if (logo !== 'apple') expect(logoFile(logo)).toMatch(new RegExp(`/${logo}\\.`))
})

test('knows the properties that have pictures', () => {
  expect(['$browser', '$initial_os', '$os_name', '$device_type', '$geoip_country_code', '$webview_app'].map(iconKindOf)).toEqual(['browser', 'system', 'system', 'device', 'country', 'app'])
  expect(['browser', '$browser_version', '$constructor', undefined].map(iconKindOf)).toEqual([null, null, null, null])
})

test('a picture alone says its name, and one beside a text does not repeat it', () => {
  const { container } = render(
    <>
      <ValueIcon kind="country" value="FI" label="Finland" />
      <p>
        <WithIcon property="$browser" value="Chrome">
          Chrome
        </WithIcon>
      </p>
      <p>
        <WithIcon property="$pathname" value="Chrome">
          /path
        </WithIcon>
      </p>
    </>,
  )
  expect(screen.getByRole('img', { name: 'Finland' }).title).toBe('Finland')
  expect(screen.getAllByRole('img')).toHaveLength(1)
  expect(screen.getByText('Chrome').querySelector('img')?.getAttribute('src')).toMatch(/chrome\.svg/)
  expect(screen.getByText('/path').children).toHaveLength(0)
  expect(container.querySelectorAll('[data-value-icon]')).toHaveLength(2)
})

test('what is not known has a neutral picture', () => {
  const { container } = render(
    <>
      <ValueIcon kind="browser" value="Something new" />
      <ValueIcon kind="system" value="PlayStation" />
      <ValueIcon kind="device" value={null} />
    </>,
  )
  expect(container.querySelectorAll('svg')).toHaveLength(3)
  expect(container.querySelector('img')).toBeNull()
})

test('the legend of a breakdown has them', () => {
  const result = (label: string, count: number) => ({ label, breakdown_value: label, count, data: [], days: [] })
  const chart = <PieChart title="Browsers" results={[result('Chrome', 3), result('$$_posthog_breakdown_other_$$', 1)]} />
  const { container, unmount } = render(<ChartIcons value={breakdownIcons({ breakdown: '$browser', breakdown_type: 'event' })}>{chart}</ChartIcons>)
  expect(container.querySelectorAll('[data-value-icon="browser"]')).toHaveLength(1)
  unmount()
  expect(breakdownIcons({ breakdown: '$pathname', breakdown_type: 'event' })).toBeNull()
})

test('the groups of a retention table have them', () => {
  // Nothing has a size here, and a table waits until it has one and is seen.
  const sight = watchSight()
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(600)
  const values = [{ count: 4, label: 'Day 0' }, { count: 2, label: 'Day 1' }]
  const group = (breakdown_value: string) => ({ date: '2026-01-01T00:00:00Z', label: 'Day 0', values, breakdown_value })
  const table = <RetentionTable title="Retention" results={[group('DE'), group('FI')]} interval="day" timezone="UTC" />
  const { container } = render(<ChartIcons value={breakdownIcons({ breakdown: '$geoip_country_code', breakdown_type: 'person' })}>{table}</ChartIcons>)
  sight.reach()
  expect(container.querySelectorAll('tbody th [data-value-icon="country"]')).toHaveLength(2)
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

test('a condition has those of its values, unless they are too many or only a part of one', () => {
  const icons = (filter: Partial<PropertyFilter>) => {
    const { container, unmount } = render(<>{filterIcon({ type: 'event', key: '$browser', operator: 'exact', ...filter } as PropertyFilter)}</>)
    const count = container.querySelectorAll('[data-value-icon="browser"]').length
    unmount()
    return count
  }
  expect(icons({ value: ['Chrome', 'Safari'] })).toBe(2)
  expect(icons({ value: 'Chrome' })).toBe(1)
  expect(icons({ value: ['a', 'b', 'c', 'd'] })).toBe(0)
  expect(icons({ operator: 'icontains', value: 'Chr' })).toBe(0)
  expect(icons({ key: '$pathname', value: ['/'] })).toBe(0)
})
