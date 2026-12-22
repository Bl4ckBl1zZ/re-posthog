import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// Run from web/. The app's own build and dist/ are not touched.
export default defineConfig({
  root: 'src/charts/gallery',
  base: './',
  plugins: [react(), tailwindcss()],
  build: { outDir: '../../../node_modules/.charts-gallery', emptyOutDir: true },
})
