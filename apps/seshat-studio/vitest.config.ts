import { resolve } from 'node:path'
import { defineConfig } from 'vitest/config'

// The page's tests: the pure functions of the chat (a workflow run's view, the stream's reducers, the presenter, the error
// texts, the blocks a finished answer converts to). No window, no host, no network: a `.test.ts` beside what it tests.
// `vite.config.ts` is the page's own build (root `src/renderer`, its Tailwind and React plugins); a test needs none of that.
export default defineConfig({
  resolve: { alias: { '@renderer': resolve('src/renderer') } },
  test: {
    environment: 'node',
    include: ['src/renderer/**/*.test.ts'],
  },
})
