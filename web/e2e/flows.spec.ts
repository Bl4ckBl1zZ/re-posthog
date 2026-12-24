import { readFile } from 'node:fs/promises'

import type { Locator, Page } from '@playwright/test'

import { dashboards } from '../src/features/dashboards/mock'
import type { World } from '../src/testing/world'
import { expect, test } from './fixtures'

// What people do with the mouse and the keyboard on the way through several parts of the app.

const isNarrow = (page: Page) => (page.viewportSize()?.width ?? 0) < 768
const DASHBOARD = '/project/1/dashboard/1'
const tileOf = (page: Page, name: string) => page.locator('.react-grid-item', { hasText: name })
const middle = async (locator: Locator) => {
  const { x, y, width, height } = (await locator.boundingBox())!
  return { x: x + width / 2, y: y + height / 2 }
}

async function drag(page: Page, from: { x: number; y: number }, to: { x: number; y: number }) {
  await page.mouse.move(from.x, from.y)
  await page.mouse.down()
  // A drag begins after a few pixels, and the other tiles follow while it goes on.
  await page.mouse.move(from.x + (to.x - from.x) / 2, from.y + (to.y - from.y) / 2, { steps: 8 })
  await page.mouse.move(to.x, to.y, { steps: 8 })
  await page.mouse.up()
}

test.describe('tiles', () => {
  const PLANS = 104
  const placeOf = (world: World, id = PLANS) => dashboards(world).items[0]?.tiles.find((tile) => tile.id === id)?.layouts.sm

  // How many columns and rows the mouse goes, and where the tile is then. It begins at 3, 6 with 6 by 4.
  for (const [edge, columns, rows, place] of [
    ['e', 2, 0, { x: 3, w: 8, h: 4 }],
    ['w', -2, 0, { x: 1, w: 8, h: 4 }],
    ['w', 2, 0, { x: 5, w: 4, h: 4 }],
    ['s', 0, 2, { x: 3, w: 6, h: 6 }],
    ['se', -2, -1, { x: 3, w: 4, h: 3 }],
    ['sw', -1, 1, { x: 2, w: 7, h: 5 }],
  ] as const) {
    test(`resize from ${edge} by ${columns} and ${rows}, and take it back`, async ({ page, world }) => {
      test.skip(isNarrow(page), 'Tiles stand below each other on phones.')
      const tiles = dashboards(world).items[0]!.tiles
      Object.assign(tiles.find(({ id }) => id === PLANS)!.layouts.sm!, { x: 3 })
      // Something below it, so that the window has room for a tile that gets higher. The others are at the end of the page.
      if (rows > 0) tiles.push({ ...structuredClone(tiles[0]!), id: 300, layouts: { sm: { x: 0, y: 10, w: 12, h: 10 } } })
      await page.goto(DASHBOARD)
      const tile = tileOf(page, 'Plans')
      await expect(tile.getByRole('table', { name: 'Plans' })).toBeVisible()
      // In the middle of the window, so that there is room on all sides.
      await tile.evaluate((element) => element.scrollIntoView({ block: 'center', behavior: 'instant' }))
      const box = (await tile.boundingBox())!
      const from = await middle(tile.locator(`.react-resizable-handle-${edge}`))
      await drag(page, from, { x: from.x + (columns * box.width) / 6, y: from.y + (rows * box.height) / 4 })
      await expect.poll(() => placeOf(world)).toMatchObject(place)
      await page.keyboard.press('Control+z')
      await expect.poll(() => placeOf(world)).toMatchObject({ x: 3, w: 6, h: 4 })
    })
  }

  test('a tile is dragged into a group and back', async ({ page, world }) => {
    test.skip(isNarrow(page), 'Tiles stand below each other on phones.')
    const [first] = dashboards(world).items
    first!.customization = { groups: { sales: { title: 'Sales' } } }
    const plans = first!.tiles.find(({ id }) => id === PLANS)!
    Object.assign(plans, { group_key: 'sales' })
    // Low, so that both tiles are in the window at once.
    Object.assign(plans.layouts.sm!, { h: 2 })
    const groupOf = (id: number) => first!.tiles.find((tile) => tile.id === id)?.group_key ?? null
    await page.goto(DASHBOARD)
    const group = page.getByRole('region', { name: 'Sales' })
    await expect(group.getByRole('table', { name: 'Plans' })).toBeVisible()
    await group.evaluate((element) => element.scrollIntoView({ block: 'end', behavior: 'instant' }))
    const inGroup = (await tileOf(page, 'Plans').boundingBox())!
    await drag(page, await middle(tileOf(page, 'Orders this week').locator('.dashboard-tile-handle')), { x: inGroup.x + inGroup.width + 250, y: inGroup.y + 30 })
    await expect.poll(() => groupOf(103)).toBe('sales')
    await expect(group.getByRole('heading', { name: 'Orders this week' })).toBeVisible()
    await page.keyboard.press('Control+z')
    await expect.poll(() => groupOf(103)).toBeNull()
    await expect(group.getByRole('heading', { name: 'Orders this week' })).toBeHidden()
  })

  test('a drag over a chart zooms the whole dashboard, and Back undoes it', async ({ page, world }) => {
    await page.goto(DASHBOARD)
    const plot = page.getByRole('figure', { name: 'Daily visitors' }).getByRole('application')
    await plot.scrollIntoViewIfNeeded()
    const { x, y, width } = (await plot.boundingBox())!
    await drag(page, { x: x + width * 0.4, y: y + 40 }, { x: x + width * 0.7, y: y + 40 })
    await expect(page.getByRole('button', { name: '1 unsaved filter' })).toBeVisible()
    const asked = () => world.requests.findLast(({ path }) => path === '/api/environments/1/query/')?.body.filters_override as { date_from?: string } | undefined
    await expect.poll(() => asked()?.date_from).toMatch(/^2026-12-/)
    await page.goBack()
    await expect(page.getByRole('button', { name: '1 unsaved filter' })).toBeHidden()
  })

  test('a right click on a result says what can be done with it', async ({ page, checkPage }) => {
    test.skip(isNarrow(page), 'Phones have no right click.')
    await page.goto(DASHBOARD)
    const plot = page.getByRole('figure', { name: 'Daily visitors' }).getByRole('application')
    const { x, y, width } = (await plot.boundingBox())!
    await page.mouse.move(x + width / 2, y + 60)
    await page.mouse.click(x + width / 2, y + 60, { button: 'right' })
    const menu = page.getByRole('menu', { name: 'This result' })
    await expect(menu.getByRole('menuitem', { name: /^Filter dashboard by this result/ })).toBeDisabled()
    await expect(menu.getByRole('menuitem', { name: 'View recordings' })).toBeVisible()
    await checkPage('dashboard-result-menu')
    await menu.getByRole('menuitem', { name: 'View people' }).click()
    await expect(page.getByRole('dialog').getByText('ada@example.com')).toBeVisible()
  })

  test('a long dashboard is exported in one piece, as a picture and as a PDF', async ({ page, world }) => {
    const [first] = dashboards(world).items
    const [, , , plans] = first!.tiles
    for (let row = 0; row < 8; row++) first!.tiles.push({ ...structuredClone(plans!), id: 300 + row, layouts: { sm: { x: 0, y: 20 + row * 4, w: 12, h: 4 } } })
    await page.addInitScript(() => {
      // A window for printing would stop the test. What would be on the paper is kept instead.
      const { contentWindow } = Object.getOwnPropertyDescriptors(HTMLIFrameElement.prototype)
      Object.defineProperty(HTMLIFrameElement.prototype, 'contentWindow', {
        ...contentWindow,
        get(this: HTMLIFrameElement) {
          const view = contentWindow.get?.call(this) as Window | null
          if (view && this.style.visibility === 'hidden') {
            view.print = () => {
              const image = view.document.querySelector('img')
              document.body.dataset.printed = JSON.stringify([view.document.title, image?.naturalWidth, image?.naturalHeight])
            }
          }
          return view
        },
      })
    })
    await page.goto(DASHBOARD)
    await expect(page.getByRole('heading', { level: 1, name: 'Shop overview' })).toBeVisible()
    await page.getByRole('button', { name: 'Open the panel with actions and details' }).click()
    const saved = page.waitForEvent('download')
    await page.getByRole('button', { name: 'Export as PNG' }).click()
    const file = await saved
    expect(file.suggestedFilename()).toMatch(/^Shop[ -]overview.*\.png$/i)
    const picture = await readFile(await file.path())
    const [width, height] = [picture.readUInt32BE(16), picture.readUInt32BE(20)]
    // All tiles, and not only those in the window.
    expect(height / width).toBeGreaterThan(isNarrow(page) ? 5 : 2)
    await page.getByRole('button', { name: 'Export as PDF' }).click()
    await expect.poll(() => page.evaluate(() => document.body.dataset.printed)).toBeTruthy()
    const [title, printedWidth, printedHeight] = JSON.parse((await page.evaluate(() => document.body.dataset.printed)) ?? '[]') as [string, number, number]
    expect(title).toBe('Shop overview')
    expect(printedHeight / printedWidth).toBeCloseTo(height / width, 1)
  })
})

test('keys one after the other lead to a page', async ({ page }) => {
  await page.goto('/project/1/insights')
  await expect(page.getByRole('link', { name: /Visits per day/ })).toBeVisible()
  // Somebody who types in the search does not want to go anywhere.
  await page.getByRole('searchbox', { name: 'Search for insights' }).fill('')
  await page.keyboard.type('sql')
  await expect(page).toHaveURL(/insights\?.*search=sql/)
  await page.getByRole('heading', { level: 1 }).click()
  for (const key of 'sql') await page.keyboard.press(key)
  await expect(page).toHaveURL(/\/project\/1\/sql/)
  await page.getByRole('heading', { level: 1 }).or(page.getByRole('button', { name: 'Run' })).first().waitFor()
})

test('a list remembers its search and filters, also in the way back from an item', async ({ page }) => {
  await page.goto('/project/1/insights')
  await page.getByRole('searchbox', { name: 'Search for insights' }).fill('visit')
  await expect(page).toHaveURL(/search=visit/)
  await page.getByRole('button', { name: 'Tags', exact: true }).click()
  await page.getByRole('checkbox', { name: 'marketing' }).click()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('link', { name: /From visit to order/ })).toBeHidden()
  await page.getByRole('link', { name: /Visits per day/ }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Visits per day' })).toBeVisible()
  await page.getByRole('main').getByRole('link', { name: 'Insights', exact: true }).click()
  await expect(page.getByRole('searchbox', { name: 'Search for insights' })).toHaveValue('visit')
  await expect(page.getByRole('button', { name: 'Tags: marketing' })).toBeVisible()
  // And days later, from an address without them.
  await page.goto('/project/1/annotations')
  await page.goto('/project/1/insights')
  await expect(page.getByRole('searchbox', { name: 'Search for insights' })).toHaveValue('visit')
  await expect(page.getByRole('button', { name: 'Tags: marketing' })).toBeVisible()
})
