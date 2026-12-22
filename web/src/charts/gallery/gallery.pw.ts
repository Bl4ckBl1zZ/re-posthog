import { expect, test, type Page } from '@playwright/test'

const SHOTS = 'node_modules/.charts-shots'

/** Makes the window as tall as the page, so that every chart is on screen and drawn. */
async function open(page: Page, view: string, theme: string, width: number) {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(String(error)))
  page.on('console', (message) => message.type() === 'error' && errors.push(message.text()))
  await page.setViewportSize({ width, height: 900 })
  await page.goto(`/?view=${view}&theme=${theme}`)
  await page.locator('main').waitFor()
  for (let i = 0; i < 3; i++) {
    const height = await page.evaluate(() => document.documentElement.scrollHeight)
    await page.setViewportSize({ width, height })
    await page.waitForTimeout(200)
  }
  return errors
}

for (const view of ['charts', 'edges', 'shapes']) {
  for (const theme of ['light', 'dark']) {
    for (const width of [1280, 420]) {
      test(`${view} ${theme} ${width}`, async ({ page }) => {
        const errors = await open(page, view, theme, width)
        const { height } = page.viewportSize()!
        for (let y = 0, part = 1; y < height; y += 1500, part++) {
          const path = `${SHOTS}/${view}-${theme}-${width}-${part}.png`
          await page.screenshot({ path, clip: { x: 0, y, width, height: Math.min(1500, height - y) } })
        }
        expect(errors).toEqual([])
        // Nothing may stick out sideways.
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
      })
    }
  }
}

const card = (page: Page, name: string) => page.locator(`[data-card="${name}"]`)

test('pointer shows values and picks a point', async ({ page }) => {
  await open(page, 'charts', 'light', 1280)
  const plot = card(page, 'Line with goal and notes').getByRole('application')
  await plot.hover({ position: { x: 300, y: 120 } })
  await expect(page.locator('.chart-tip')).toContainText('Pageview')
  await expect(page.locator('.chart-tip')).toContainText('Target: 1,500')
  await page.screenshot({ path: `${SHOTS}/tooltip.png`, clip: { x: 0, y: 0, width: 1280, height: 500 } })
  await plot.click({ position: { x: 300, y: 120 } })
  await expect(page.locator('[data-picked]')).toContainText('"day":"2026-')
})

test('every plot works with the keyboard', async ({ page }) => {
  await open(page, 'charts', 'light', 1280)
  const plots = await page.getByRole('application').all()
  expect(plots.length).toBeGreaterThan(18)
  for (const plot of plots) {
    await plot.focus()
    await page.keyboard.press('ArrowRight')
    const first = await plot.getByRole('status').textContent()
    expect(first, await plot.getAttribute('aria-label') ?? '').not.toBe('')
    await page.keyboard.press('ArrowRight')
    expect(await plot.getByRole('status').textContent()).not.toBe(first)
  }
  const line = card(page, 'Line with goal and notes').getByRole('application')
  await line.focus()
  await page.keyboard.press('End')
  await expect(line.getByRole('status')).toHaveText(/Tue, Dec 22, 2026 \(in progress\), Pageview/)
  await page.keyboard.press('ArrowDown')
  await expect(line.getByRole('status')).toHaveText(/Sign up/)
  await page.keyboard.press('Enter')
  await expect(page.locator('[data-picked]')).toContainText('"day":"2026-12-22"')
  await page.keyboard.press('Escape')
  await expect(page.locator('.chart-tip')).toHaveCount(0)
})

test('legend hides a series and keeps the other colours', async ({ page }) => {
  await open(page, 'charts', 'light', 1280)
  const chart = card(page, 'Line with goal and notes')
  const swatch = chart.getByRole('button', { name: 'Sign up' }).locator('path').first()
  const colour = await swatch.getAttribute('stroke')
  await chart.getByRole('button', { name: 'Pageview' }).click()
  await expect(chart.getByRole('button', { name: 'Pageview' })).toHaveAttribute('aria-pressed', 'false')
  expect(await swatch.getAttribute('stroke')).toBe(colour)
  await chart.getByRole('application').hover({ position: { x: 300, y: 120 } })
  await expect(page.locator('.chart-tip')).not.toContainText('Pageview')
})

test('table view, CSV and PNG', async ({ page }) => {
  await open(page, 'charts', 'dark', 1280)
  const saved = async (name: string, button: string) => {
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      card(page, name).getByRole('button', { name: button }).click(),
    ])
    const path = `${SHOTS}/export-${download.suggestedFilename()}`
    await download.saveAs(path)
    return path
  }
  const names = ['Line with goal and notes', 'Funnel', 'World map', 'Retention', 'Paths', 'Number']
  for (const name of names) {
    const start = Date.now()
    await saved(name, 'Download as PNG')
    console.log(`PNG of ${name}: ${Date.now() - start} ms`)
  }
  expect(await saved('Line with goal and notes', 'Download as CSV')).toMatch(/Line-with-goal-and-notes\.csv$/)
  const chart = card(page, 'Line with goal and notes')
  await chart.getByRole('button', { name: 'Table' }).click()
  await expect(chart.getByRole('table')).toContainText('Mon, Nov 23, 2026')
  await expect(chart.getByRole('row')).toHaveCount(31)
})

test('the tokens that charts use are in the built CSS', async ({ page }) => {
  await page.goto('/')
  const names = ['text', 'muted', 'surface', 'line', 'accent', 'danger'].map((name) => `--color-${name}`)
  const missing = await page.evaluate(
    (all) => all.filter((name) => !getComputedStyle(document.documentElement).getPropertyValue(name)),
    names,
  )
  expect(missing).toEqual([])
})

test('a theme switch redraws', async ({ page }) => {
  await open(page, 'charts', 'light', 1280)
  const pixel = () =>
    page.evaluate(() => {
      const canvas = document.querySelector('canvas')!
      const data = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data
      let sum = 0
      for (let i = 0; i < data.length; i += 4) sum += data[i + 3]! > 200 ? data[i]! : 0
      return sum
    })
  const light = await pixel()
  await page.evaluate(() => (document.documentElement.dataset.theme = 'dark'))
  await expect.poll(pixel).not.toBe(light)
})
