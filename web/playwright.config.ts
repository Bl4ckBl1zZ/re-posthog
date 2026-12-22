import { defineConfig, devices } from '@playwright/test'

const chrome = devices['Desktop Chrome']
const wide = { ...chrome, viewport: { width: 1440, height: 900 } }
const narrow = { ...chrome, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true }

/** Runs against `dist`, so build first. Each worker serves it on its own port: see e2e/fixtures.ts. */
export default defineConfig({
  testDir: 'e2e',
  testMatch: '*.spec.ts',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  workers: 6,
  reporter: [['list']],
  projects: [
    { name: 'light-1440', use: { ...wide, colorScheme: 'light' } },
    { name: 'dark-1440', use: { ...wide, colorScheme: 'dark' } },
    { name: 'light-390', use: { ...narrow, colorScheme: 'light' } },
    { name: 'dark-390', use: { ...narrow, colorScheme: 'dark' } },
  ],
})
