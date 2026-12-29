#!/usr/bin/env node
/**
 * Verify the publishable package contents via `pnpm pack --dry-run`
 * and validate DSH display metadata (`locale/*.json` + `icon.svg`).
 *
 * Options:
 *   --require-native                   fail if current platform's anchored_core.node is missing
 *   --require-platforms a,b,c          fail if any listed <platform>-<arch> addon is missing
 */
import { spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const requireNative = process.argv.includes('--require-native')
const platformsFlagIdx = process.argv.indexOf('--require-platforms')
const requiredPlatforms =
  platformsFlagIdx >= 0 && process.argv[platformsFlagIdx + 1]
    ? process.argv[platformsFlagIdx + 1].split(',').map((s) => s.trim()).filter(Boolean)
    : []
if (requireNative) {
  const current = `${process.platform}-${process.arch}`
  if (!requiredPlatforms.includes(current)) requiredPlatforms.push(current)
}

const pkg = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'))
const dshRange = String(pkg?.engines?.dsh ?? '')
if (!dshRange || (!dshRange.includes('0.3.') && !dshRange.includes('0.4.'))) {
  console.error(`package:check failed: engines.dsh must target 0.3.x/0.4.x, got ${dshRange}`)
  process.exit(1)
}

for (const localeFile of ['locale/en.json', 'locale/zh.json']) {
  const parsed = JSON.parse(readFileSync(join(root, localeFile), 'utf8'))
  const meta = parsed?.meta
  if (!meta || typeof meta.title !== 'string' || meta.title.trim().length === 0) {
    console.error(`package:check failed: ${localeFile} must define non-empty meta.title`)
    process.exit(1)
  }
  if (typeof meta.description !== 'string' || meta.description.trim().length === 0) {
    console.error(`package:check failed: ${localeFile} must define non-empty meta.description`)
    process.exit(1)
  }
  if ('name' in meta) {
    console.error(`package:check failed: ${localeFile} must use meta.title instead of meta.name`)
    process.exit(1)
  }
}

const patchYaml = readFileSync(join(root, 'cordis.patch.yml'), 'utf8')
if (!patchYaml.includes("'@deepseek-ai/dsh-agent-preset'") || !/^\s+id:\s*anchored\s*$/m.test(patchYaml)) {
  console.error('package:check failed: cordis.patch.yml must declare standalone @deepseek-ai/dsh-agent-preset id: anchored')
  process.exit(1)
}
if (!/^\s*-\s*anchored\s*$/m.test(patchYaml)) {
  console.error('package:check failed: cordis.patch.yml must scope anchored-tool-bootstrap targetPresets to anchored')
  process.exit(1)
}
for (const removedPkg of ['@deepseek-ai/dsh-workflow-ptc', '@deepseek-ai/dsh-tool-workflow', 'workflowEngine']) {
  if (patchYaml.includes(removedPkg)) {
    console.error(`package:check failed: cordis.patch.yml must not reference removed DSH 0.4 entry "${removedPkg}"`)
    process.exit(1)
  }
}
for (const requiredParityEntry of ['@deepseek-ai/dsh-progress-updates', 'customSkillDirs', '@deepseek-ai/dsh-agent-preset/package.json']) {
  if (!patchYaml.includes(requiredParityEntry)) {
    console.error(`package:check failed: cordis.patch.yml missing DSH 0.4 parity entry "${requiredParityEntry}"`)
    process.exit(1)
  }
}

const result = spawnSync('pnpm pack --dry-run', {
  cwd: root,
  encoding: 'utf8',
  shell: true,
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

const escapeRegex = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
const hasEntry = (suffix) => {
  const re = new RegExp(`(?:^|\\s)${escapeRegex(suffix)}$`)
  return packedFiles.some((line) => re.test(line))
}

const requiredEntries = [
  'lib/index.js',
  'lib/index.d.ts',
  'cordis.patch.yml',
  'locale/en.json',
  'locale/zh.json',
  'icon.svg',
  'package.json',
  ...requiredPlatforms.map((plat) => `native/${plat}/anchored_core.node`),
]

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
