import type { Page } from '@playwright/test'

import { expect, test } from './fixtures'

const url = '/project/1/replay'

/** What somebody has chosen before. */
const choose = (page: Page, choices: Record<string, unknown>) =>
  page.addInitScript((text) => localStorage.setItem('replay preferences', text), JSON.stringify(choices))

// The check for accessibility tries to run scripts in the recorded page, and the browser reports each.
test.describe(() => {
  test.use({ allowErrors: true })

  test('list and player, with filters that count at once', async ({ page, checkPage }) => {
    await page.goto(url)
    const list = page.getByRole('list', { name: 'Recordings', exact: true })
    await expect(list.getByRole('button', { name: 'visitor-1001' })).toBeVisible()
    await expect(page.frameLocator('iframe[title="Recorded page"]').getByText('Beans of the month')).toBeVisible()
    await page.keyboard.press('Space')
    await checkPage('replay')
    await page.getByRole('button', { name: 'Filters', exact: true }).click()
    await page.getByRole('button', { name: 'Add filter' }).click()
    await checkPage('replay-add-filter')
    await page.keyboard.press('Escape')
    await checkPage('replay-filters')
    await page.getByRole('tab', { name: 'Saved filters' }).click()
    await page.getByRole('button', { name: 'Long and with errors', exact: true }).click()
    await expect(page).toHaveURL(/savedFilterId=pl-saved/)
    await expect(page.getByRole('group', { name: 'Filters that are on' }).getByText('Console: errors')).toBeVisible()
    await expect(list.getByRole('button', { name: 'visitor-1001' })).toBeHidden()
  })

  test('a click changes the recording and the address, and the list stays', async ({ page }) => {
    await page.goto(url)
    const list = page.getByRole('list', { name: 'Recordings', exact: true })
    await list.getByRole('button', { name: 'visitor-1002' }).click()
    await expect(page).toHaveURL(/sessionRecordingId=session-2/)
    // The keys belong to the player, which has to be there.
    await expect(page.getByRole('slider', { name: 'Position' })).toBeVisible()
    await page.keyboard.press('n')
    await expect(page).toHaveURL(/sessionRecordingId=session-3/)
    await expect(page.getByRole('slider', { name: 'Position' })).toBeVisible()
    await page.keyboard.press('t')
    await expect(list).toBeHidden()
    await page.keyboard.press('t')
    await expect(list).toBeVisible()
  })

  test('plays by itself, skips inactivity and follows', async ({ page, checkPage }) => {
    await choose(page, { isDev: true, network: ['fetch', 'doc'], console: ['info', 'warn', 'error'] })
    await page.goto(`${url}/session-0`)
    const frame = page.frameLocator('iframe[title="Recorded page"]')
    await expect(frame.getByText('Beans of the month')).toBeVisible()
    const position = page.getByRole('slider', { name: 'Position' })
    await page.getByLabel('Speed').selectOption('4')
    // Half a minute without use is left out.
    await expect(frame.getByText('Something went wrong')).toBeVisible({ timeout: 10_000 })
    await expect(page.getByRole('button', { name: 'Play again (space)' })).toBeVisible({ timeout: 10_000 })
    await page.getByRole('button', { name: /Basket opened/ }).click()
    await expect(frame.getByText('Order now')).toBeVisible()
    await expect.poll(async () => Number(await position.inputValue())).toBeLessThan(40_000)
    await expect(page.getByRole('button', { name: /POST \/api\/orders/ })).toBeVisible()
    // The value that says most about the event.
    await expect(page.getByText('€ 24.00')).toBeVisible()
    await page.keyboard.press('Space')
    await checkPage('replay-player')
    if ((page.viewportSize()?.width ?? 0) > 1000) {
      // All controls are on one line, also beside the inspector.
      const middle = async (name: string) => {
        const box = await page.getByRole('button', { name, exact: true }).boundingBox()
        return box ? box.y + box.height / 2 : NaN
      }
      expect(Math.abs((await middle('Full screen (F)')) - (await middle('Go to start')))).toBeLessThan(3)
    }
    await page.getByRole('tab', { name: 'Network' }).click()
    await checkPage('replay-network')
    await page.getByRole('button', { name: 'Expand' }).click()
    await checkPage('replay-facts')
  })
})

test('a saved filter of PostHog names what it leaves out', async ({ page, checkPage }) => {
  await page.goto(`${url}/playlists/pl-posthog`)
  await expect(page).toHaveURL(/savedFilterId=pl-posthog/)
  await page.getByRole('button', { name: /^Filters/ }).first().click()
  await expect(page.getByText('$browser is Chrome or $browser is Safari').or(page.getByText('Browser is Chrome or Browser is Safari'))).toBeVisible()
  await checkPage('replay-saved-filter')
})

// Each request that is blocked is an error in the log of the browser.
test.describe(() => {
  test.use({ allowErrors: true })

  test('a recorded page runs nothing, and shows files of other servers until somebody blocks them', async ({ page, world }) => {
    const outside: string[] = []
    await page.context().route('https://outside.example/**', (route) => {
      outside.push(new URL(route.request().url()).pathname)
      if (route.request().url().endsWith('.css')) return route.fulfill({ status: 200, contentType: 'text/css', body: 'p{color:rgb(1, 2, 3)}' })
      return route.fulfill({ status: 200, contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>' })
    })

    const dot = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
    let id = 10
    const element = (tagName: string, attributes: object = {}, childNodes: unknown[] = []) => ({ type: 2, id: id++, tagName, attributes, childNodes })
    const text = (textContent: string) => ({ type: 3, id: id++, textContent })
    const picture = (name: string) => ({
      type: 0,
      id: 1,
      childNodes: [
        element('html', {}, [
          element('head', {}, [
            element('meta', { 'http-equiv': 'refresh', content: '0;url=https://outside.example/refresh' }),
            element('meta', { name: 'referrer', content: 'unsafe-url' }),
            element('link', { rel: 'stylesheet', href: `https://outside.example/${name}.css`, crossorigin: 'anonymous', integrity: 'sha384-AAAA' }),
            element('style', {}, [text(`body{background:url(https://outside.example/${name}-back.png)}`)]),
          ]),
          element('body', {}, [
            element('p', {}, [text(`Page ${name}`)]),
            element('img', { src: `https://outside.example/${name}.png`, onerror: 'parent.hacked=1', referrerpolicy: 'unsafe-url' }),
            element('img', { src: `http://outside.example/${name}-http.png`, crossorigin: 'anonymous' }),
            element('img', { srcset: `https://outside.example/${name}-set.png 1x`, loading: 'lazy' }),
            element('img', { src: '/api/own.png' }),
            element('iframe', { src: 'https://outside.example/frame' }),
            element('script', {}, [text('parent.hacked = 1')]),
            element('video', { src: `https://outside.example/${name}.mp4`, autoplay: true }),
            { ...element('canvas', { width: 200, height: 100 }), id: name === 'one' ? 7 : 8 },
          ]),
        ]),
      ],
    })
    const frame = { rr_type: 'ImageBitmap', args: [{ rr_type: 'Blob', type: 'image/png', data: [{ rr_type: 'ArrayBuffer', base64: dot }] }] }
    const draw = (canvas: number) => ({
      source: 9, id: canvas, type: 0, displayWidth: 200, displayHeight: 100,
      commands: [{ property: 'clearRect', args: [0, 0, 200, 100] }, { property: 'drawImage', args: [frame, 0, 0, 200, 100] }],
    })
    let start = 0
    const events = () => [
      [0, 4, { href: 'https://shop.example.com/', width: 800, height: 600 }],
      [1, 2, { node: picture('one'), initialOffset: { top: 0, left: 0 } }],
      [2, 3, { source: 10, family: 'Outside', fontSource: 'url(https://outside.example/font.woff2)', buffer: false }],
      [3, 3, draw(7)],
      [30_000, 2, { node: picture('two'), initialOffset: { top: 0, left: 0 } }],
      [30_001, 3, draw(8)],
    ].map(([after, type, data]) => ['w', { type, timestamp: start + (after as number), data }])
    world.intercept = ({ path }) => {
      if (path.endsWith('/blocks')) {
        const at = new Date(start).toISOString()
        return Response.json({ results: [{ id: 'b', window_id: 'w', first_timestamp: at, last_timestamp: at, event_count: 5, size: 9, is_missing: false }], next: null })
      }
      return path.endsWith('/snapshots') ? new Response(events().map((line) => `${JSON.stringify(line)}\n`).join('')) : undefined
    }
    // It plays at once, and must not skip to the second picture while the first is looked at.
    await page.addInitScript(() => localStorage.setItem('replay preferences', JSON.stringify({ skips: false })))
    await page.goto('/project/1/insights')
    const recording = (await page.evaluate((path) => fetch(path).then((answer) => answer.json()), '/api/projects/1/session_recordings/session-0')) as { start_time: string }
    start = Date.parse(recording.start_time)

    // After the first picture of the canvas.
    await page.goto(`${url}/session-0?t=1`)
    const recorded = page.frameLocator('iframe[title="Recorded page"]')
    const canvas = recorded.locator('canvas > img')
    const look = async (name: string) => {
      await expect(recorded.getByText(`Page ${name}`)).toBeVisible()
      await expect(canvas).toBeVisible()
      expect(await canvas.evaluate((image: HTMLImageElement) => [image.offsetWidth, image.offsetHeight, image.naturalWidth])).toEqual([200, 100, 1])
      // For whatever is asked for a moment later.
      await page.waitForTimeout(500)
      expect(await page.evaluate(() => 'hacked' in window)).toBe(false)
      // What came to our server. The browser also names requests that it has blocked.
      expect(world.requests.map(({ path }) => path)).not.toContain('/api/own.png')
    }
    await look('one')
    // The second full picture goes into the same frame.
    await page.getByRole('slider', { name: 'Position' }).fill('31000')
    await look('two')
    for (const file of ['.png', '-back.png', '-http.png', '-set.png', '.css']) await expect.poll(() => outside).toContain(`/two${file}`)
    await expect(recorded.getByText('Page two')).toHaveCSS('color', 'rgb(1, 2, 3)')
    const never = ['/frame', '/refresh']
    for (const path of never) expect(outside).not.toContain(path)

    // Somebody who does not want it says so once.
    await page.getByRole('button', { name: 'Block pictures, fonts and styles from other servers' }).click()
    await look('two')
    outside.length = 0
    await page.reload()
    await look('one')
    expect(outside).toEqual([])
    await page.getByRole('button', { name: 'Load pictures, fonts and styles from other servers' }).click()
    await look('one')
    await expect.poll(() => outside).toContain('/one.png')
    for (const path of never) expect(outside).not.toContain(path)
  })

  test('is shared with a link', async ({ page, world, checkPage }) => {
    await page.goto(`${url}/session-0?t=50`)
    await page.getByRole('button', { name: 'Share', exact: true }).click()
    await page.getByRole('menuitem', { name: 'Share public link' }).click()
    await page.getByRole('switch', { name: 'Share with a link' }).click()
    await expect(page.getByTitle(/\/shared\/link-session-0/).first()).toBeVisible()
    await page.getByRole('checkbox', { name: 'Start at' }).uncheck()
    await checkPage('replay-share')
    world.signedIn = false
    await page.goto('/shared/link-session-0?t=50')
    const recorded = page.frameLocator('iframe[title="Recorded page"]')
    await expect(recorded.getByText('Something went wrong')).toBeVisible()
    expect(Number(await page.getByRole('slider', { name: 'Position' }).inputValue())).toBeGreaterThanOrEqual(50_000)
    await page.getByRole('button', { name: /^Network/ }).click()
    await page.getByRole('button', { name: /GET \/api\/basket/ }).click()
    await expect(recorded.getByText('Order now')).toBeVisible()
    await page.keyboard.press('Space')
    await checkPage('shared-recording')
  })
})

test('a link opens at its time, and keys work after a click', async ({ page }) => {
  await page.goto(`${url}/session-0?t=50`)
  const frame = page.frameLocator('iframe[title="Recorded page"]')
  await expect(frame.getByText('Something went wrong')).toBeVisible()
  const position = page.getByRole('slider', { name: 'Position' })
  const time = async () => Number(await position.inputValue())
  // The button keeps the focus, but the keys are for the player.
  await page.getByRole('button', { name: 'Pause (space)' }).click()
  const before = await time()
  expect(before).toBeGreaterThanOrEqual(50_000)
  await page.keyboard.press('ArrowLeft')
  await expect.poll(time).toBe(before - 10_000)
  await expect(frame.getByText('Order now')).toBeVisible()
  await page.keyboard.press('Space')
  await expect(page.getByRole('button', { name: 'Pause (space)' })).toBeVisible()
})

test('collections', async ({ page, checkPage }) => {
  await page.goto(`${url}/session-3`)
  await page.getByRole('button', { name: 'Add to collection' }).click()
  await page.getByRole('checkbox', { name: 'Broken checkouts' }).click()
  await expect(page.getByText('Added to Broken checkouts')).toBeVisible()
  await page.goto(`${url}/playlists`)
  await expect(page.getByRole('link', { name: 'Broken checkouts' })).toBeVisible()
  await checkPage('replay-collections')
  await page.getByRole('link', { name: 'Broken checkouts' }).click()
  await expect(page.getByRole('list', { name: 'Recordings in this collection' }).getByRole('button', { name: 'visitor-1003' })).toBeVisible()
})

test('the kiosk plays without the rest of the page', async ({ page, checkPage }) => {
  await page.goto(`${url}/kiosk`)
  await expect(page.getByRole('button', { name: 'Start kiosk' })).toBeVisible()
  await checkPage('replay-kiosk')
  await page.getByRole('button', { name: 'Start kiosk' }).click()
  await expect(page.getByRole('region', { name: 'Kiosk' })).toBeVisible()
  await expect(page.frameLocator('iframe[title="Recorded page"]').getByText('Beans of the month')).toBeVisible()
  await page.getByRole('button', { name: 'Leave kiosk mode (Esc)' }).click()
  await expect(page.getByRole('button', { name: 'Start kiosk' })).toBeVisible()
})

test('settings and a trigger group', async ({ page, checkPage }) => {
  await page.goto(`${url}/settings`)
  await expect(page.getByRole('switch', { name: 'Record user sessions' })).toBeVisible()
  await checkPage('replay-settings')
  await page.getByRole('button', { name: 'Add group' }).click()
  await page.getByLabel('Group name').fill('Pay')
  await checkPage('replay-trigger-group')
  await page.getByRole('button', { name: 'Save group' }).click()
  await expect(page.getByRole('article', { name: 'Pay' })).toBeVisible()
})

test('a recording that is gone', async ({ page, checkPage }) => {
  await page.goto('/project/1/recordings/none')
  await expect(page.getByText('This recording does not exist')).toBeVisible()
  await checkPage('replay-gone')
})
