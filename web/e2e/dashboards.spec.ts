import type { Page } from '@playwright/test'

import { dashboards } from '../src/features/dashboards/mock'
import { expect, test } from './fixtures'

const heading = (page: Page, name: string) => page.getByRole('heading', { level: 1, name })
const isNarrow = (page: Page) => (page.viewportSize()?.width ?? 0) < 768

test('a dashboard with its tiles', async ({ page, checkPage }) => {
  await page.goto('/project/1/dashboard/1')
  await expect(heading(page, 'Shop overview')).toBeVisible()
  // On phones it is far below, and is only calculated once it comes into sight.
  await page.getByRole('heading', { level: 2, name: 'Plans' }).scrollIntoViewIfNeeded()
  await expect(page.getByRole('table', { name: 'Plans' })).toBeVisible()
  await checkPage('dashboard')
  await page.getByRole('button', { name: 'Full screen' }).click()
  await expect(page.getByRole('button', { name: 'Leave full screen' })).toBeVisible()
  await checkPage('dashboard-full')
})

test('drag and resize a tile', async ({ page, world, checkPage }) => {
  test.skip(isNarrow(page), 'Tiles stand below each other on phones.')
  await page.goto('/project/1/dashboard/1')
  await page.getByRole('button', { name: 'Arrange' }).click()
  await checkPage('dashboard-arrange')
  const tile = page.locator('.react-grid-item', { hasText: 'Plans' })
  await tile.scrollIntoViewIfNeeded()
  const from = (await tile.locator('.dashboard-tile-handle').boundingBox())!
  await page.mouse.move(from.x + 60, from.y + 5)
  await page.mouse.down()
  await page.mouse.move(from.x + 400, from.y + 20, { steps: 8 })
  await page.mouse.move(from.x + 700, from.y + 20, { steps: 8 })
  await page.mouse.up()
  // It glides to its place.
  await page.waitForTimeout(400)
  await tile.locator('.react-resizable-handle').scrollIntoViewIfNeeded()
  const corner = (await tile.locator('.react-resizable-handle').boundingBox())!
  await page.mouse.move(corner.x + 10, corner.y + 10)
  await page.mouse.down()
  await page.mouse.move(corner.x + 10, corner.y - 86, { steps: 8 })
  await page.mouse.up()
  await page.getByRole('button', { name: 'Save layout' }).click()
  await expect(page.getByRole('button', { name: 'Arrange' })).toBeVisible()
  const place = dashboards(world).items[0]?.tiles.find(({ id }) => id === 104)?.layouts.sm
  expect(place?.x).toBeGreaterThan(2)
  expect(place?.h).toBe(3)
})

test('home, sharing dialog and the shared page', async ({ page, world, checkPage }) => {
  await page.goto('/project/1/home')
  await expect(page.getByRole('heading', { level: 2, name: 'Shop overview' })).toBeVisible()
  await checkPage('home')
  await page.goto('/project/1/dashboard/1')
  await page.getByRole('button', { name: 'Share', exact: true }).click()
  await page.getByRole('switch', { name: 'Share with a link' }).click()
  await expect(page.getByText(/\/shared\/token/).first()).toBeVisible()
  await checkPage('sharing')
  const token = dashboards(world).sharing.get('dashboards/1')?.access_token
  await page.goto(`/shared/${token}`)
  await expect(page.getByRole('table', { name: 'Plans' })).toBeVisible()
  await checkPage('shared-dashboard')
})
