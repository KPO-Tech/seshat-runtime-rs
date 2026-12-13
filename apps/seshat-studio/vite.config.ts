import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { resolve } from 'node:path'

// What the page may load and reach, in the built app (the policy of the Tauri window it replaces): its own files, the host on the
// loopback, images and fonts as data (and GitHub's profile pictures), workers from blobs. Not in development, where Vite's hot reload
// needs inline scripts and a socket. The browser tabs of the window are separate views: this policy covers the Studio page only.
const CSP = [
  "default-src 'self'",
  "connect-src 'self' http://127.0.0.1:*",
  "img-src 'self' data: blob: http://127.0.0.1:* https://avatars.githubusercontent.com",
  "style-src 'self' 'unsafe-inline'",
  "font-src 'self' data:",
  "frame-src http://127.0.0.1:*",
  "worker-src 'self' blob:",
  "script-src 'self' 'wasm-unsafe-eval'"
].join('; ')

const contentSecurityPolicy = () => ({
  name: 'seshat-content-security-policy',
  apply: 'build' as const,
  transformIndexHtml: () => [{ tag: 'meta', attrs: { 'http-equiv': 'Content-Security-Policy', content: CSP }, injectTo: 'head-prepend' as const }]
})

// The page of Seshat Studio, built as a plain web page for Electron's window. In development (`npm run dev`) it is served on
// port 5188 and finds the host through VITE_BACKEND and VITE_BACKEND_TOKEN; in the app, the shell gives it both.
export default defineConfig({
  base: './',
  root: resolve('src/renderer'),
  publicDir: resolve('public'),
  plugins: [react(), tailwindcss(), contentSecurityPolicy()],
  resolve: { alias: { '@renderer': resolve('src/renderer') } },
  clearScreen: false,
  server: { port: 5188, strictPort: true },
  build: { outDir: resolve('dist'), emptyOutDir: true, target: 'es2022' }
})
