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
  await page.getByRole('button', { name: 'Open the panel with actions and details' }).click()
  await expect(page.getByRole('button', { name: 'Delete dashboard' })).toBeVisible()
  await checkPage('dashboard-panel')
  await page.getByRole('button', { name: 'Full screen' }).click()
  await expect(page.getByRole('button', { name: 'Exit full screen' })).toBeVisible()
  await checkPage('dashboard-full')
})

test('drag and resize a tile at any time, and take it back', async ({ page, world }) => {
  test.skip(isNarrow(page), 'Tiles stand below each other on phones.')
  const place = () => dashboards(world).items[0]?.tiles.find(({ id }) => id === 104)?.layouts.sm
  await page.goto('/project/1/dashboard/1')
  const tile = page.locator('.react-grid-item', { hasText: 'Plans' })
  await tile.scrollIntoViewIfNeeded()
  const from = (await tile.locator('.dashboard-tile-handle').boundingBox())!
  await page.mouse.move(from.x + from.width / 2, from.y + 5)
  await page.mouse.down()
  await page.mouse.move(from.x + 400, from.y + 20, { steps: 8 })
  await page.mouse.move(from.x + 700, from.y + 20, { steps: 8 })
  await page.mouse.up()
  // It saves itself.
  await expect.poll(() => place()?.x).toBeGreaterThan(2)
  const { x } = place()!
  // It glides to its place.
  await page.waitForTimeout(400)
  const corner = tile.locator('.react-resizable-handle-se')
  await corner.scrollIntoViewIfNeeded()
  const at = (await corner.boundingBox())!
  await page.mouse.move(at.x + 10, at.y + 10)
  await page.mouse.down()
  await page.mouse.move(at.x + 10, at.y - 86, { steps: 8 })
  await page.mouse.up()
  await expect.poll(() => place()?.h).toBe(3)
  await page.keyboard.press('Control+z')
  await expect.poll(() => place()?.h).toBe(4)
  expect(place()?.x).toBe(x)
  await page.getByRole('button', { name: 'Undo' }).first().click()
  await expect.poll(() => place()?.x).toBe(0)
})

test('a filter is a step in the history', async ({ page }) => {
  await page.goto('/project/1/dashboard/1')
  await page.getByRole('combobox', { name: 'Grouped by' }).click()
  await page.getByRole('option', { name: 'week' }).click()
  await expect(page.getByRole('button', { name: '1 unsaved filter' })).toBeVisible()
  await page.goBack()
  await expect(page.getByRole('button', { name: '1 unsaved filter' })).toBeHidden()
  await expect(heading(page, 'Shop overview')).toBeVisible()
})

test('texts are written as they will look, and the list has its filters', async ({ page, checkPage }) => {
  await page.goto('/project/1/dashboard/1?tile=new')
  const dialog = page.getByRole('dialog', { name: 'Add text' })
  await dialog.getByRole('textbox', { name: 'Text' }).fill('# Goals\n\n**Grow**')
  // The cursor is in the last line, so the signs of the first one are out of sight.
  await expect(dialog.locator('.cm-heading')).toHaveText('Goals')
  await expect(dialog.locator('.cm-bold')).toContainText('Grow')
  await checkPage('dashboard-text')
  await dialog.getByRole('button', { name: 'Add text' }).click()
  await expect(page.getByRole('heading', { level: 2, name: 'Goals' })).toBeInViewport()
  await page.goto('/project/1/dashboard')
  await expect(page.getByRole('link', { name: 'Marketing' })).toBeVisible()
  await checkPage('dashboards')
})

test('home, sharing dialog and the shared page', async ({ page, world, checkPage }) => {
  await page.goto('/project/1/home')
  await expect(page.getByRole('heading', { level: 2, name: 'Shop overview' })).toBeVisible()
  await checkPage('home')
  await page.goto('/project/1/dashboard/1/sharing')
  await page.getByRole('switch', { name: 'Share with a link' }).click()
  await expect(page.getByText(/\/shared\/token/).first()).toBeVisible()
  await checkPage('sharing')
  const token = dashboards(world).sharing.get('dashboards/1')?.access_token
  await page.goto(`/shared/${token}`)
  await expect(page.getByRole('table', { name: 'Plans' })).toBeVisible()
  await checkPage('shared-dashboard')
})
