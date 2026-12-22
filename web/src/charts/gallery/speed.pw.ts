import { expect, test, type Page } from '@playwright/test'

test.describe.configure({ mode: 'serial' })

const drawn = (page: Page) =>
  page.evaluate(() => [...document.querySelectorAll('canvas')].filter((canvas) => canvas.width !== 300).length)

async function load(page: Page, height: number, count: number) {
  await page.setViewportSize({ width: 1320, height })
  await page.addInitScript(() => {
    const times: number[] = []
    Object.assign(window, { longTasks: times })
    new PerformanceObserver((list) => list.getEntries().forEach((entry) => times.push(Math.round(entry.duration)))).observe({
      type: 'longtask',
      buffered: true,
    })
  })
  await page.goto('/?view=dashboard')
  await page.waitForFunction(
    (wanted) => [...document.querySelectorAll('canvas')].filter((canvas) => canvas.width !== 300).length >= wanted,
    count,
    { polling: 'raf' },
  )
  return page.evaluate(() => ({
    ms: Math.round(performance.now() - performance.getEntriesByName('charts-start')[0]!.startTime),
    longTasks: (window as unknown as { longTasks: number[] }).longTasks,
  }))
}

test('twenty charts of 50 series and 365 points', async ({ page }) => {
  const all = await load(page, 6000, 20)
  console.log('all 20 on screen:', JSON.stringify(all))
  expect(all.ms).toBeLessThan(5000)
})

test('only charts near the screen are drawn, and scrolling stays smooth', async ({ page }) => {
  const first = await load(page, 900, 4)
  await page.waitForTimeout(300)
  const count = await drawn(page)
  console.log('900px window:', JSON.stringify({ ...first, drawn: count }))
  expect(count).toBeLessThan(12)
  const frames = await page.evaluate(async () => {
    const times: number[] = []
    let last = performance.now()
    const end = document.documentElement.scrollHeight - innerHeight
    for (let y = 0; y <= end; y += 40) {
      scrollTo(0, y)
      await new Promise(requestAnimationFrame)
      const now = performance.now()
      times.push(now - last)
      last = now
    }
    times.sort((a, b) => a - b)
    const at = (part: number) => Math.round(times[Math.floor((times.length - 1) * part)]! * 10) / 10
    return { frames: times.length, median: at(0.5), p95: at(0.95), worst: at(1) }
  })
  console.log('scrolling past all 20, ms per frame:', JSON.stringify(frames))
  expect(await drawn(page)).toBe(20)
  expect(frames.median).toBeLessThan(34)
})

test('moving over a chart', async ({ page }) => {
  await load(page, 900, 4)
  const plot = page.getByRole('application').first()
  const box = (await plot.boundingBox())!
  const times = await page.evaluate(
    async ({ x, y, width }) => {
      const element = document.querySelector('.chart-plot')!
      const times: number[] = []
      for (let i = 0; i < 60; i++) {
        const start = performance.now()
        element.dispatchEvent(
          new PointerEvent('pointermove', { bubbles: true, clientX: x + 60 + (i / 60) * (width - 80), clientY: y + 100 + i }),
        )
        await new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve)))
        times.push(performance.now() - start)
      }
      return times.sort((a, b) => a - b)
    },
    box,
  )
  console.log('hover to next frame, ms:', JSON.stringify({ median: Math.round(times[30]!), worst: Math.round(times[59]!) }))
  expect(times[30]!).toBeLessThan(50)
})
