#!/usr/bin/env node
/**
 * Verify the publishable package contents via `pnpm pack --dry-run`.
 *
 * Options:
 *   --require-native  fail if native/<platform>-<arch>/anchored_core.node is missing from the tarball
 */
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const requireNative = process.argv.includes('--require-native')
const platformArch = `${process.platform}-${process.arch}`

const pnpmCmd = process.platform === 'win32' ? 'pnpm.cmd' : 'pnpm'
const result = spawnSync(pnpmCmd, ['pack', '--dry-run'], {
  cwd: root,
  encoding: 'utf8',
  shell: process.platform === 'win32',
})

if (result.error !== undefined) {
  console.error(`package:check failed to run pnpm pack: ${result.error.message}`)
  process.exit(1)
}
if (result.status !== 0) {
  console.error(result.stderr || result.stdout)
  process.exit(result.status ?? 1)
}

const output = `${result.stdout}\n${result.stderr}`
const packedFiles = output
  .split(/\r?\n/)
  .map((line) => line.trim())
  .filter((line) => line.length > 0 && !line.startsWith('Tarball') && !line.startsWith('package:'))

const hasEntry = (suffix) => packedFiles.some((line) => line.endsWith(suffix) || line.includes(suffix))

const requiredEntries = [
  'lib/index.js',
  'lib/index.d.ts',
  'cordis.patch.yml',
  'locale/en.json',
  'locale/zh.json',
  'package.json',
]
if (requireNative) {
  requiredEntries.push(`native/${platformArch}/anchored_core.node`)
}

for (const entry of requiredEntries) {
  if (!hasEntry(entry)) {
    console.error(`package:check failed: missing required entry "${entry}" in pack output`)
    process.exit(1)
  }
}

const forbiddenPrefixes = ['src/', 'crates/', 'target/', 'test/']
for (const line of packedFiles) {
  for (const prefix of forbiddenPrefixes) {
    if (line.startsWith(prefix) || line.includes(` ${prefix}`)) {
      console.error(`package:check failed: forbidden source/build path "${line}" found in pack output`)
      process.exit(1)
    }
  }
}

console.log(`package:check ok (${requiredEntries.length} required entries verified)`)
