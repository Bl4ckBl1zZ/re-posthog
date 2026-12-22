import { defineConfig } from '@playwright/test'

declare const process: { env: Record<string, string | undefined> }

const port = Number(process.env.CHARTS_PORT ?? 22110)

// From web/, after building the gallery:
//   vite build --config src/charts/gallery/vite.config.ts
//   playwright test --config src/charts/gallery/playwright.config.ts
export default defineConfig({
  testDir: '.',
  testMatch: '*.pw.ts',
  fullyParallel: true,
  workers: 4,
  outputDir: '../../../node_modules/.charts-results',
  reporter: 'list',
  use: { baseURL: `http://127.0.0.1:${port}` },
  webServer: {
    // Serves the built files.
    command: `node_modules/.bin/vite preview --config src/charts/gallery/vite.config.ts --host 127.0.0.1 --port ${port} --strictPort`,
    cwd: '../../..',
    url: `http://127.0.0.1:${port}`,
  },
})
