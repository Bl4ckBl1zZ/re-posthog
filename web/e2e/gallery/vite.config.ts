import { fileURLToPath } from 'node:url'

import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url))

/** Builds one page with every component, only for the browser tests. It is never shipped. */
export default defineConfig({
  root: here('.'),
  base: '/gallery/',
  publicDir: false,
  plugins: [react(), tailwindcss()],
  resolve: { alias: { '@': here('../../src') } },
  build: { outDir: here('dist'), emptyOutDir: true },
})
