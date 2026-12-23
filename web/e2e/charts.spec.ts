import { readFileSync } from 'node:fs'

import { expect, test } from './fixtures'

const read = (path: string) => readFileSync(new URL(`../src/charts/${path}`, import.meta.url), 'utf8')

test('the app has every colour that charts use', async ({ page }) => {
  const names = [...new Set((read('core/theme.ts') + read('charts.css')).match(/--color-[a-z-]+/g))]
  expect(names.length).toBeGreaterThan(3)
  await page.goto('/project/1/dashboard')
  await expect(page.getByRole('heading', { name: 'Dashboards', level: 1 })).toBeVisible()
  const missing = await page.evaluate((all) => {
    const style = getComputedStyle(document.documentElement)
    return all.filter((name) => style.getPropertyValue(name).trim() === '')
  }, names)
  expect(missing).toEqual([])
})

test('charts redraw in the colours of a new theme', async ({ page }) => {
  await page.goto('/gallery/')
  // Charts draw once they are on screen.
  const chart = page.getByRole('figure', { name: 'Orders' })
  await chart.scrollIntoViewIfNeeded()
  const canvas = chart.locator('canvas')
  /** How many pixels have exactly the first series colour of each theme. */
  const count = () =>
    canvas.evaluate((element: HTMLCanvasElement) => {
      const { data } = element.getContext('2d')?.getImageData(0, 0, element.width, element.height) ?? { data: [] }
      const found = { light: 0, dark: 0 }
      for (let i = 0; i < data.length; i += 4) {
        const color = `${data[i]},${data[i + 1]},${data[i + 2]},${data[i + 3]}`
        if (color === '37,125,224,255') found.light++
        if (color === '51,140,237,255') found.dark++
      }
      return { light: found.light > 100, dark: found.dark > 100 }
    })
  for (const theme of ['light', 'dark', 'light'] as const) {
    await page.evaluate((name) => (document.documentElement.dataset.theme = name), theme)
    await expect.poll(count).toEqual({ light: theme === 'light', dark: theme === 'dark' })
  }
})
