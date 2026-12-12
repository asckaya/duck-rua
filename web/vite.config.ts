import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { viteSingleFile } from 'vite-plugin-singlefile'

// The daemon serves one file and nothing else, so the build is one file: no asset directory, no
// MIME type to guess, nothing to lose on an update. `outDir` is where the Rust side includes it
// from, so `cargo build` never needs node.
export default defineConfig({
  plugins: [react(), tailwindcss(), viteSingleFile()],
  server: {
    port: 5173,
    proxy: {
      '/api': { target: 'http://127.0.0.1:8770', changeOrigin: false },
    },
  },
  // `bun run preview` serves the built single file with the same proxy, so the artefact that
  // ships is the artefact that gets looked at.
  preview: {
    port: 4173,
    proxy: {
      '/api': { target: 'http://127.0.0.1:8770', changeOrigin: false },
    },
  },
  build: {
    // `assets/` holds the built page and nothing else: Vite empties it on every build, so a
    // hand-written file that lives there has a shorter life than the machine it runs on.
    outDir: '../crates/agentd-panel/assets',
    emptyOutDir: true,
    target: 'es2022',
    assetsInlineLimit: 100_000_000,
    cssMinify: true,
    sourcemap: false,
  },
})
