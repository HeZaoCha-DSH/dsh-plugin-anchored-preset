#!/usr/bin/env node
/**
 * Build the napi-rs addon and copy it to
 * native/<platform>-<arch>/anchored_core.node.
 *
 * Options:
 *   --debug      build the debug profile (default: release)
 *   --no-locked  do not pass --locked to cargo (default: locked)
 */
import { spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, renameSync, rmSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const args = process.argv.slice(2)
const profile = args.includes('--debug') ? 'debug' : 'release'
const locked = !args.includes('--no-locked')
const platformArch = `${process.platform}-${process.arch}`

const crateManifest = join(root, 'crates', 'anchored-napi', 'Cargo.toml')
if (!existsSync(crateManifest)) {
  console.error(`build:native failed: missing ${crateManifest}`)
  process.exit(1)
}

const targetDir = process.env.CARGO_TARGET_DIR
  ? resolve(root, process.env.CARGO_TARGET_DIR)
  : join(root, 'target')

const cargoArgs = [
  'build',
  '--manifest-path',
  crateManifest,
  '--package',
  'anchored-napi',
  ...(profile === 'release' ? ['--release'] : []),
  ...(locked ? ['--locked'] : []),
]

const cargo = process.env.CARGO ?? 'cargo'
const build = spawnSync(cargo, cargoArgs, { cwd: root, stdio: 'inherit' })
if (build.error !== undefined) {
  console.error(
    `build:native failed to start cargo: ${build.error.message}. ` +
      'Install the Rust toolchain pinned by rust-toolchain.toml (rustup) and retry.',
  )
  process.exit(1)
}
if (build.status !== 0) {
  process.exit(build.status ?? 1)
}

const artifactByPlatform = {
  win32: 'anchored_napi.dll',
  linux: 'libanchored_napi.so',
  darwin: 'libanchored_napi.dylib',
}
const artifactName = artifactByPlatform[process.platform]
if (artifactName === undefined) {
  console.error(`build:native failed: unsupported host platform "${process.platform}".`)
  process.exit(1)
}

const candidatePaths = [artifactName, 'anchored_napi.node']
  .map((name) => join(targetDir, profile, name))
  .filter((candidate) => existsSync(candidate))
if (candidatePaths.length === 0) {
  console.error(
    `build:native failed: cargo reported success but neither ${join(targetDir, profile, artifactName)} ` +
      `nor ${join(targetDir, profile, 'anchored_napi.node')} exists.`,
  )
  process.exit(1)
}
const builtPath = candidatePaths.sort((left, right) => statSync(right).mtimeMs - statSync(left).mtimeMs)[0]

const destinationDir = join(root, 'native', platformArch)
const destinationPath = join(destinationDir, 'anchored_core.node')
const backupPath = `${destinationPath}.old`
mkdirSync(destinationDir, { recursive: true })
rmSync(backupPath, { force: true })
try {
  copyFileSync(builtPath, destinationPath)
} catch (err) {
  const code = err && typeof err === 'object' ? err.code : undefined
  if ((code === 'EBUSY' || code === 'EPERM') && existsSync(destinationPath)) {
    try {
      renameSync(destinationPath, backupPath)
      copyFileSync(builtPath, destinationPath)
    } catch (retryErr) {
      console.error(
        `build:native failed (${code}): ${destinationPath} is locked. ` +
          'Close running DeepSeek Harness / Electron processes that hold anchored_core.node and retry.',
      )
      throw retryErr
    }
  } else {
    throw err
  }
}

const bytes = statSync(destinationPath).size
if (bytes === 0) {
  console.error(`build:native failed: wrote an empty addon at ${destinationPath}`)
  process.exit(1)
}
console.log(`build:native ok -> native/${platformArch}/anchored_core.node (${bytes} bytes)`)
