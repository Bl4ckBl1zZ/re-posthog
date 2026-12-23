import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { readFileSync } from 'node:fs'
import { defineConfig, type Plugin } from 'vitest/config'

/** What the SDK of websites loads from /static/ while it runs. The server embeds them. */
const SDK_SCRIPTS = [
  'array', 'lazy-recorder', 'posthog-recorder', 'recorder', 'recorder-v2', 'surveys',
  'exception-autocapture', 'web-vitals', 'web-vitals-with-attribution', 'web-vitals-soft-navs',
  'web-vitals-with-attribution-soft-navs', 'dead-clicks-autocapture', 'tracing-headers', 'logs',
  'network-metrics', 'web-experiments', 'customizations.full',
]

const sdkScripts = (): Plugin => ({
  name: 'sdk-scripts',
  apply: 'build',
  generateBundle() {
    for (const name of SDK_SCRIPTS) {
      const source = readFileSync(new URL(`node_modules/posthog-js/dist/${name}.js`, import.meta.url))
      this.emitFile({ type: 'asset', fileName: `static/${name}.js`, source })
    }
  },
})

export default defineConfig({
  plugins: [react(), tailwindcss(), sdkScripts()],
  resolve: { tsconfigPaths: true },
  test: {
    environment: 'happy-dom',
    include: ['src/**/*.test.{ts,tsx}'],
    setupFiles: ['src/testing/setup.ts'],
    testTimeout: 15_000,
  },
})
