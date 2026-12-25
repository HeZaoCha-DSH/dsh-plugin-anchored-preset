/**
 * Native N-API addon loader and typed binding contract for `anchored_core.node`.
 */

import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const PACKAGE_ROOT = fileURLToPath(new URL('../', import.meta.url))

/** Native ABI version expected by this TypeScript shell. */
export const EXPECTED_ABI_VERSION = 5

/** Canonical task anchor modes produced by the Rust classifier. */
export const ANCHOR_MODES = [
  'weak',
  'spec',
  'react',
  'plan',
  'web_research',
  'office_doc',
  'orchestration',
  'interactive_ops',
] as const

export type AnchorMode = (typeof ANCHOR_MODES)[number]

export interface ProjectionState {
  readonly mode: AnchorMode | null
  readonly promoted: boolean
  readonly fullPower?: boolean | undefined
}

export interface HostFacts {
  readonly visibleTools: string[]
  readonly inheritedTools: string[]
  readonly planActive: boolean
}

export interface Directive {
  readonly releaseRestriction: boolean
  readonly restrictAllow?: string[] | null
  readonly suppressContexts?: boolean | null
  readonly effectiveMode?: AnchorMode | null
  readonly fallbackReason?: string | null
  readonly fullPower?: boolean | null
}

export interface EventOutcome {
  readonly directive: Directive
  readonly needsFacts: boolean
}

export interface SectionInput {
  readonly name: string
  readonly order?: number
  readonly hasText: boolean
  readonly complete?: boolean
  readonly replacement?: string
  readonly retire?: boolean
}

export interface PromptPlan {
  readonly personaText: string
  readonly keep: number[]
}

/** Typed N-API binding exported by `anchored_core.node` (`AnchoredRuntime`). */
export interface AnchoredRuntimeBinding {
  abiVersion(): number
  coreVersion(): string
  foldableEventTypes(): string[]
  liveEventTypes(): string[]
  projectionInit(): ProjectionState
  projectionApply(state: ProjectionState, event: object): ProjectionState | null
  prepare(
    sessionId: string,
    persisted: ProjectionState,
    claimed: object | null | undefined,
    facts: HostFacts,
  ): Directive
  onSessionEvent(sessionId: string, event: object): EventOutcome
  reevaluate(sessionId: string, facts: HostFacts): Directive
  reportRestrictFailed(sessionId: string): Directive
  disposeSession(sessionId: string): Directive
  assemblePrompt(
    sessionId: string,
    modelId: string | null | undefined,
    planActive: boolean,
    sections: readonly SectionInput[],
  ): PromptPlan | null
  isFullPower?(sessionId: string): boolean
  setFullPower?(sessionId: string, enabled: boolean): Directive
  dispose(): void
}

export type NativeUnavailableReason =
  | 'missing'
  | 'load-failed'
  | 'invalid-module'
  | 'abi-mismatch'
  | 'invalid-config'
  | 'init-failed'

export class NativeUnavailableError extends Error {
  readonly expectedPath: string
  readonly platformArch: string
  readonly reason: NativeUnavailableReason

  constructor(
    message: string,
    details: { expectedPath: string; platformArch: string; reason: NativeUnavailableReason; cause?: unknown },
  ) {
    super(message, details.cause === undefined ? undefined : { cause: details.cause })
    this.name = 'NativeUnavailableError'
    this.expectedPath = details.expectedPath
    this.platformArch = details.platformArch
    this.reason = details.reason
  }
}

export interface LoadNativeCoreOptions {
  modulePath?: string
  platform?: NodeJS.Platform
  arch?: string
}

export function nativePlatformArch(
  platform: NodeJS.Platform = process.platform,
  arch: string = process.arch,
): string {
  return `${platform}-${arch}`
}

export function resolveNativeModulePath(
  platform: NodeJS.Platform = process.platform,
  arch: string = process.arch,
): string {
  return join(PACKAGE_ROOT, 'native', nativePlatformArch(platform, arch), 'anchored_core.node')
}

export const NATIVE_MODULE_PATH: string = resolveNativeModulePath()

/** Load and validate the native `AnchoredRuntime` addon (no silent JS fallback). */
export function loadAnchoredRuntime(
  configJson: string,
  options: LoadNativeCoreOptions = {},
): AnchoredRuntimeBinding {
  const platform = options.platform ?? process.platform
  const arch = options.arch ?? process.arch
  const platformArch = nativePlatformArch(platform, arch)
  const modulePath = options.modulePath ?? resolveNativeModulePath(platform, arch)
  const RuntimeCtor = loadRuntimeConstructor(modulePath, platformArch)

  let runtime: AnchoredRuntimeBinding
  try {
    runtime = new RuntimeCtor(configJson)
  } catch (error) {
    const configRejected = error instanceof Error && error.message.startsWith('AnchoredError:invalid_request:')
    throw new NativeUnavailableError(
      configRejected
        ? `anchored-preset native runtime rejected configuration (${platformArch}): ${boundedMessage(error)}`
        : `anchored-preset native runtime failed to initialize (${platformArch}): ${boundedMessage(error)}`,
      {
        expectedPath: modulePath,
        platformArch,
        reason: configRejected ? 'invalid-config' : 'init-failed',
        cause: error,
      },
    )
  }

  let actualAbi: number | undefined
  try {
    actualAbi = typeof runtime.abiVersion === 'function' ? runtime.abiVersion() : undefined
  } catch {
    actualAbi = undefined
  }
  if (actualAbi !== EXPECTED_ABI_VERSION) {
    try {
      runtime.dispose?.()
    } catch {
      // Ignore cleanup errors on mismatched addon.
    }
    throw new NativeUnavailableError(
      `anchored-preset native addon ABI mismatch (${platformArch}): expected ${EXPECTED_ABI_VERSION}, ` +
        `got ${String(actualAbi)}. Run \`pnpm build:native\` to rebuild the native addon.`,
      { expectedPath: modulePath, platformArch, reason: 'abi-mismatch' },
    )
  }

  return runtime
}

function loadRuntimeConstructor(
  modulePath: string,
  platformArch: string,
): new (configJson: string) => AnchoredRuntimeBinding {
  if (!existsSync(modulePath)) {
    throw new NativeUnavailableError(
      `anchored-preset native addon is not built: expected ${modulePath} for ${platformArch}. ` +
        'Run `pnpm build:native` (requires the Rust toolchain in rust-toolchain.toml).',
      { expectedPath: modulePath, platformArch, reason: 'missing' },
    )
  }
  let loaded: unknown
  try {
    const require = createRequire(import.meta.url)
    loaded = require(modulePath)
  } catch (error) {
    throw new NativeUnavailableError(
      `anchored-preset native addon failed to load from ${modulePath} (${platformArch}, Node ${process.version}): ${boundedMessage(error)}`,
      { expectedPath: modulePath, platformArch, reason: 'load-failed', cause: error },
    )
  }
  const RuntimeCtor = findRuntimeConstructor(loaded)
  if (RuntimeCtor === undefined) {
    throw new NativeUnavailableError(
      `anchored-preset native addon loaded from ${modulePath} does not export AnchoredRuntime`,
      { expectedPath: modulePath, platformArch, reason: 'invalid-module' },
    )
  }
  return RuntimeCtor
}

function findRuntimeConstructor(loaded: unknown): (new (configJson: string) => AnchoredRuntimeBinding) | undefined {
  if (typeof loaded !== 'object' || loaded === null) return undefined
  const record = loaded as Record<string, unknown>
  if (typeof record['AnchoredRuntime'] === 'function') {
    return record['AnchoredRuntime'] as new (configJson: string) => AnchoredRuntimeBinding
  }
  const def = record['default']
  if (typeof def === 'object' && def !== null) {
    const nested = (def as Record<string, unknown>)['AnchoredRuntime']
    if (typeof nested === 'function') {
      return nested as new (configJson: string) => AnchoredRuntimeBinding
    }
  }
  return undefined
}

function boundedMessage(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error)
  return message.length <= 500 ? message : `${message.slice(0, 499)}…`
}
