import { expect, test } from './fixtures'

const url = '/project/1/replay'

test('list with filters', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByText('visitor-1001')).toBeVisible()
  await checkPage('replay')
  await page.getByRole('button', { name: 'Filters' }).click()
  await page.getByRole('button', { name: 'Add a property or cohort' }).click()
  await page.getByRole('option', { name: 'Paying customers' }).click()
  await page.getByRole('button', { name: 'Add a property or cohort' }).click()
  await page.getByRole('option', { name: '$browser' }).first().click()
  await expect(page.getByRole('combobox', { name: 'Condition' })).toHaveCount(2)
  await page.getByRole('combobox', { name: 'Values' }).fill('Firefox')
  await page.getByRole('option', { name: 'Firefox' }).first().click()
  await page.keyboard.press('Escape')
  await checkPage('replay-filters')
})

test('a saved filter of PostHog names what it leaves out', async ({ page, checkPage }) => {
  await page.goto(`${url}/playlists`)
  await page.getByRole('link', { name: 'Slow checkouts' }).click()
  await expect(page.getByText('$browser is Chrome or $browser is Safari')).toBeVisible()
  await checkPage('replay-saved-filter')
  await page.getByRole('link', { name: 'Show the recordings' }).click()
  await expect(page.getByRole('button', { name: 'Filters (4)' })).toBeVisible()
})

test('triggers for recordings', async ({ page, checkPage }) => {
  await page.goto(`${url}/settings`)
  await page.getByLabel('On these pages', { exact: true }).fill('/checkout\n(')
  await expect(page.getByText('This is not a regular expression: (')).toBeVisible()
  await checkPage('replay-triggers')
})

// The check for accessibility tries to run scripts in the recorded page, and the browser reports each.
test.describe(() => {
  test.use({ allowErrors: true })

  test('plays, skips inactivity and follows', async ({ page, checkPage }) => {
    await page.goto(`${url}/session-0`)
    const frame = page.frameLocator('iframe[title="Recorded page"]')
    await expect(frame.getByText('Beans of the month')).toBeVisible()
    const position = page.getByRole('slider', { name: 'Position' })
    await checkPage('replay-player')
    await page.getByLabel('Speed').selectOption('4')
    await page.getByRole('button', { name: 'Play', exact: true }).click()
    // Half a minute without use is left out.
    await expect(frame.getByText('Something went wrong')).toBeVisible({ timeout: 10_000 })
    await expect(page.getByRole('button', { name: 'Play again' })).toBeVisible({ timeout: 10_000 })

    await page.getByRole('tab', { name: /Console/ }).click()
    await page.getByRole('button', { name: /Basket opened/ }).click()
    await expect(frame.getByText('Order now')).toBeVisible()
    await expect.poll(async () => Number(await position.inputValue())).toBeLessThan(40_000)
    await checkPage('replay-console')
    await page.getByRole('tab', { name: /Network/ }).click()
    await expect(page.getByRole('button', { name: /POST \/api\/orders/ })).toBeVisible()
    await page.getByRole('tab', { name: 'Person' }).click()
    await expect(page.getByRole('link', { name: 'All recordings of this person' })).toBeVisible()
    await checkPage('replay-person')
  })
})

// Each request that is blocked is an error in the log of the browser.
test.describe(() => {
  test.use({ allowErrors: true })

  test('a recorded page runs nothing, and asks no other server unless it may', async ({ page, world }) => {
    const outside: string[] = []
    await page.context().route('https://outside.example/**', (route) => {
      outside.push(new URL(route.request().url()).pathname)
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
            element('link', { rel: 'stylesheet', href: `https://outside.example/${name}.css` }),
            element('style', {}, [text(`body{background:url(https://outside.example/${name}-back.png)}`)]),
          ]),
          element('body', {}, [
            element('p', {}, [text(`Page ${name}`)]),
            element('img', { src: `https://outside.example/${name}.png`, onerror: 'parent.hacked=1', referrerpolicy: 'unsafe-url' }),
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
    await page.goto(url)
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
    expect(outside).toEqual([])

    await page.getByRole('button', { name: 'Load pictures and fonts from other servers' }).click()
    await look('two')
    await expect.poll(() => outside).toContain('/two.png')
    for (const path of ['/frame', '/refresh', '/two.css']) expect(outside).not.toContain(path)
    // It is remembered, and can be taken back.
    await page.reload()
    await page.getByRole('button', { name: 'Block pictures and fonts from other servers' }).click()
    await look('one')
    outside.length = 0
    await page.reload()
    await look('one')
    expect(outside).toEqual([])
  })

  test('is shared with a link', async ({ page, world, checkPage }) => {
    await page.goto(`${url}/session-0?t=50`)
    await page.getByRole('button', { name: 'Share', exact: true }).click()
    await page.getByRole('switch', { name: 'Share with a link' }).click()
    await expect(page.getByText('/shared/link-session-0?t=50')).toBeVisible()
    await checkPage('replay-share')
    world.signedIn = false
    await page.goto('/shared/link-session-0?t=50')
    const recorded = page.frameLocator('iframe[title="Recorded page"]')
    await expect(recorded.getByText('Something went wrong')).toBeVisible()
    await expect(page.getByRole('slider', { name: 'Position' })).toHaveValue('50000')
    await page.getByLabel('Search in console').fill('basket')
    await page.getByRole('button', { name: /Basket opened/ }).click()
    await expect(recorded.getByText('Order now')).toBeVisible()
    await checkPage('shared-recording')
  })
})

test('a link opens at its time, and keys work', async ({ page }) => {
  await page.goto(`${url}/session-0?t=50`)
  const frame = page.frameLocator('iframe[title="Recorded page"]')
  await expect(frame.getByText('Something went wrong')).toBeVisible()
  const position = page.getByRole('slider', { name: 'Position' })
  await expect(position).toHaveValue('50000')
  await page.keyboard.press('ArrowLeft')
  await expect(position).toHaveValue('45000')
  await expect(frame.getByText('Order now')).toBeVisible()
  await page.keyboard.press('Space')
  await expect(page.getByRole('button', { name: 'Pause', exact: true })).toBeVisible()
})

test('playlists and settings', async ({ page, checkPage }) => {
  await page.goto(`${url}/session-3`)
  await page.getByRole('button', { name: 'Add to playlist' }).click()
  await page.getByRole('menuitem', { name: 'Broken checkouts' }).click()
  await expect(page.getByText('Added to Broken checkouts')).toBeVisible()
  await page.goto(`${url}/playlists/pl-errors`)
  await expect(page.getByText('visitor-1003')).toBeVisible()
  await checkPage('replay-playlist')
  await page.goto(`${url}/playlists`)
  await checkPage('replay-playlists')
  await page.goto(`${url}/settings`)
  await expect(page.getByRole('switch', { name: 'Record sessions' })).toBeVisible()
  await checkPage('replay-settings')
})

test('a recording that is gone', async ({ page, checkPage }) => {
  await page.goto('/project/1/recordings/none')
  await expect(page.getByRole('heading', { name: 'This recording does not exist' })).toBeVisible()
  await checkPage('replay-gone')
})
