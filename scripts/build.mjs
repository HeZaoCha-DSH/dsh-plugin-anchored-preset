#!/usr/bin/env node
/**
 * Build both the Rust N-API addon and TypeScript adapter.
 */
import { spawnSync } from 'node:child_process'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))

for (const step of ['scripts/build-native.mjs', 'scripts/build-ts.mjs']) {
  const result = spawnSync(process.execPath, [join(root, step), ...process.argv.slice(2)], {
    cwd: root,
    stdio: 'inherit',
  })
  if (result.error !== undefined) {
    console.error(`build failed on ${step}: ${result.error.message}`)
    process.exit(1)
  }
  if (result.status !== 0) {
    process.exit(result.status ?? 1)
  }
}
