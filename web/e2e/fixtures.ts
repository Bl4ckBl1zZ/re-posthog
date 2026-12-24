import { createReadStream, existsSync, globSync, statSync } from 'node:fs'
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import { extname, join, normalize } from 'node:path'
import { Readable } from 'node:stream'
import type { ReadableStream } from 'node:stream/web'
import { fileURLToPath, pathToFileURL } from 'node:url'

import AxeBuilder from '@axe-core/playwright'
import { expect, type Page, test as base } from '@playwright/test'

import { createMockServer, type MockFeature, type MockServer } from '@/testing/mock'
import { shared } from '@/testing/shared'
import { createWorld, type World } from '@/testing/world'

const FEATURES = fileURLToPath(new URL('../src/features', import.meta.url))
/** The same as `src/testing/features.ts`, which only works in Vite. */
const mockFeatures: MockFeature[] = []
for (const path of globSync('*/mock.ts', { cwd: FEATURES })) {
  const { mock } = (await import(pathToFileURL(join(FEATURES, path)).href)) as { mock: MockFeature }
  mockFeatures.push(mock)
}
mockFeatures.push(...shared)

const DIST = fileURLToPath(new URL('../dist', import.meta.url))
/** A page with every component, only for these tests. */
const GALLERY = fileURLToPath(new URL('gallery/dist', import.meta.url))
const TYPES: Record<string, string> = {
  '.css': 'text/css',
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.png': 'image/png',
  '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2',
}
/** Ports of lane `f`. Change it to run the tests in another lane at the same time. */
const BASE_PORT = Number(process.env.E2E_PORT ?? 20500)

/** What `crates/api/src/server.rs` sends with every page. A browser reports each violation as an error, which fails the test. */
const POLICY = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self' 'unsafe-inline' https:",
  "img-src 'self' data: blob: https:",
  "font-src 'self' data: https:",
  "media-src 'self' data: blob: https:",
  "connect-src 'self'",
  "worker-src 'self' blob:",
  "frame-src 'self' blob:",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'self'",
  "frame-ancestors 'self'",
].join('; ')

/** Serves the built app the way the real server does: files, and `index.html` for pages. */
function sendFile(request: IncomingMessage, response: ServerResponse, url: string) {
  const isGallery = url.startsWith('/gallery/')
  const root = isGallery ? GALLERY : DIST
  const file = join(root, normalize(isGallery ? url.slice('/gallery'.length) : url))
  const found = file.startsWith(root) && existsSync(file) && statSync(file).isFile()
  if (!found && !request.headers.accept?.includes('text/html')) {
    response.writeHead(404).end()
    return
  }
  const target = found ? file : join(root, 'index.html')
  response.writeHead(200, { 'Content-Type': TYPES[extname(target)] ?? 'application/octet-stream' })
  createReadStream(target).pipe(response)
}

async function sendMock(server: MockServer, request: IncomingMessage, response: ServerResponse, url: URL) {
  const chunks: Buffer[] = []
  for await (const chunk of request) chunks.push(chunk as Buffer)
  const { method = 'GET' } = request
  const answer = await server(
    new Request(url, { method, headers: { Authorization: request.headers.authorization ?? '' }, body: method === 'GET' ? null : Buffer.concat(chunks) }),
  )
  response.writeHead(answer.status, Object.fromEntries(answer.headers))
  if (!answer.body) {
    response.end()
    return
  }
  const body = Readable.fromWeb(answer.body as ReadableStream)
  response.on('close', () => body.destroy())
  body.on('error', () => response.destroy())
  body.pipe(response)
}

interface Fixtures {
  /** Set to true where the app shows an error page: React logs what caused it. */
  allowErrors: boolean
  /** The state of the fake server. Each test starts with a fresh one and may change it. */
  world: World
  /** Checks accessibility and that nothing sticks out, and keeps a screenshot. */
  checkPage: (name: string) => Promise<void>
}

interface WorkerFixtures {
  server: { origin: string; use: (world: World) => void }
}

export const test = base.extend<Fixtures, WorkerFixtures>({
  allowErrors: [false, { option: true }],
  server: [
    async ({}, use, { parallelIndex }) => {
      let mock = createMockServer(createWorld(), mockFeatures)
      const port = BASE_PORT + parallelIndex
      const origin = `http://127.0.0.1:${port}`
      const http = createServer((request, response) => {
        response.setHeader('Content-Security-Policy', POLICY)
        const url = new URL(request.url ?? '/', origin)
        if (/^\/(api|_preflight|_health)(\/|$)/.test(url.pathname)) {
          sendMock(mock, request, response, url).catch((error: unknown) => {
            console.error(error)
            response.destroy()
          })
        } else sendFile(request, response, url.pathname)
      })
      await new Promise<void>((resolve, reject) => {
        http.once('error', reject)
        http.listen(port, '127.0.0.1', resolve)
      })
      await use({
        origin,
        use: (world) => {
          mock = createMockServer(world, mockFeatures)
        },
      })
      http.closeAllConnections()
      http.close()
    },
    { scope: 'worker' },
  ],
  baseURL: async ({ server }, use) => {
    await use(server.origin)
  },
  world: [
    async ({ server }, use) => {
      const world = createWorld()
      server.use(world)
      await use(world)
    },
    { auto: true },
  ],
  page: async ({ page, allowErrors }, use) => {
    const problems: string[] = []
    page.on('pageerror', (error) => problems.push(error.message))
    page.on('console', (message) => {
      // Chrome logs every 4xx answer. The tests check those on the page.
      if (message.type() === 'error' && !message.text().startsWith('Failed to load resource')) {
        problems.push(message.text())
      }
    })
    page.on('requestfailed', (request) => {
      const reason = request.failure()?.errorText
      // Leaving a page aborts what it was still loading.
      if (reason !== 'net::ERR_ABORTED') problems.push(`${reason ?? 'failed'}: ${request.url()}`)
    })
    await use(page)
    if (!allowErrors) expect(problems, 'errors in the browser console').toEqual([])
  },
  checkPage: async ({ page }, use, { project }) => {
    await use(async (name) => {
      await page.evaluate(() => document.fonts.ready)
      await settle(page)
      await page.screenshot({ path: `e2e/screenshots/${name}-${project.name}.png`, animations: 'disabled' })
      // Soft, so that one run tells about all pages of a test.
      const { violations } = await new AxeBuilder({ page }).analyze()
      const found = violations.flatMap(({ id, help, nodes }) =>
        nodes
          // Menus are drawn at the end of the page and are no landmark. Focus moves into them.
          .filter(({ html }) => !(id === 'region' && html.includes('role="menu"')))
          .map((node) => `${id}: ${help} at ${node.target.join(' ')}\n${node.html.slice(0, 300)}\n${node.failureSummary ?? ''}`),
      )
      expect.soft(found, `accessibility of ${name}`).toEqual([])
      const overflow = await page.evaluate(() => {
        const { scrollWidth, clientWidth } = document.documentElement
        return scrollWidth - clientWidth
      })
      expect.soft(overflow, `${name} scrolls sideways`).toBeLessThanOrEqual(0)
    })
  },
})

/**
 * Fades change contrast while they run. A popup starts its fade a few frames after the click, so this waits
 * for several quiet frames. Loading shapes pulse forever and do not count.
 */
async function settle(page: Page) {
  await page.evaluate(async () => {
    const isMoving = () =>
      document.querySelector('[data-starting-style]') !== null ||
      document
        .getAnimations()
        .some(({ playState, effect }) => playState === 'running' && effect?.getTiming().iterations !== Infinity)
    for (let quiet = 0; quiet < 5; quiet = isMoving() ? 0 : quiet + 1) {
      await new Promise((resolve) => requestAnimationFrame(resolve))
    }
  })
}

export { expect }
