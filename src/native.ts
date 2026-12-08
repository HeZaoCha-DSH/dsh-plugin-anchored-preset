/**
 * Native N-API addon loader and typed JSON bridge for `anchored_core.node`.
 */

import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { toCoreConfig, type ResolvedConfig } from './config.js'

const PACKAGE_ROOT = fileURLToPath(new URL('../', import.meta.url))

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

export interface ClassificationReport {
  readonly mode: AnchorMode
  readonly specScore: number
  readonly reactScore: number
  readonly planScore: number
  readonly webScore: number
  readonly officeScore: number
  readonly orchestrationScore: number
  readonly interactiveScore: number
}

export interface SessionAnchorState {
  readonly mode: AnchorMode | null
  readonly promoted: boolean
}

export interface SessionEventInput {
  readonly eventType: string
  readonly sourceKind?: string | null
  readonly text?: string | null
}

export interface CatalogRequest {
  readonly mode: AnchorMode
  readonly promoted: boolean
  readonly availableTools: readonly string[]
  readonly planActive?: boolean
  readonly teamActive?: boolean
}

export interface CatalogDecision {
  readonly restrictAllow: string[] | null
  readonly effectiveMode: AnchorMode
  readonly shell: string | null
  readonly fallbackReason: string | null
}

export interface PromptSectionItem {
  readonly name: string
  readonly order: number
  readonly text: string
  readonly interpolate?: boolean
  readonly complete?: boolean
  readonly replacement?: string
  readonly retire?: boolean
}

export interface PromptAssembleRequest {
  readonly mode: AnchorMode
  readonly promoted: boolean
  readonly restricted: boolean
  readonly modelId?: string
  readonly sections: readonly PromptSectionItem[]
}

/** Raw class exported by `anchored_core.node`. */
export interface RawAnchoredCore {
  classify(text: string): string
  foldEvent(stateJson: string, eventJson: string): string
  resolveCatalog(requestJson: string): string
  assemblePrompt(requestJson: string): string
  coreVersion(): string
}

/** Typed wrapper over `RawAnchoredCore`. */
export interface AnchoredEngine {
  classify(text: string): ClassificationReport
  foldEvent(state: SessionAnchorState, event: SessionEventInput): SessionAnchorState
  resolveCatalog(request: CatalogRequest): CatalogDecision
  assemblePrompt(request: PromptAssembleRequest): PromptSectionItem[]
  coreVersion(): string
}

export type NativeUnavailableReason = 'missing' | 'load-failed' | 'invalid-module' | 'invalid-config' | 'init-failed'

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

export function loadRawNativeCore(configJson: string, options: LoadNativeCoreOptions = {}): RawAnchoredCore {
  const platform = options.platform ?? process.platform
  const arch = options.arch ?? process.arch
  const platformArch = nativePlatformArch(platform, arch)
  const modulePath = options.modulePath ?? resolveNativeModulePath(platform, arch)
  const Core = loadCoreConstructor(modulePath, platformArch)
  try {
    return new Core(configJson)
  } catch (error) {
    const configRejected = error instanceof Error && error.message.startsWith('AnchoredError:invalid_request:')
    throw new NativeUnavailableError(
      configRejected
        ? `anchored-preset native core rejected configuration (${platformArch}): ${boundedMessage(error)}`
        : `anchored-preset native core failed to initialize (${platformArch}): ${boundedMessage(error)}`,
      {
        expectedPath: modulePath,
        platformArch,
        reason: configRejected ? 'invalid-config' : 'init-failed',
        cause: error,
      },
    )
  }
}

export function createAnchoredEngine(config: ResolvedConfig, options: LoadNativeCoreOptions = {}): AnchoredEngine {
  const raw = loadRawNativeCore(JSON.stringify(toCoreConfig(config)), options)
  return {
    classify(text: string): ClassificationReport {
      return JSON.parse(raw.classify(text)) as ClassificationReport
    },
    foldEvent(state: SessionAnchorState, event: SessionEventInput): SessionAnchorState {
      return JSON.parse(raw.foldEvent(JSON.stringify(state), JSON.stringify(event))) as SessionAnchorState
    },
    resolveCatalog(request: CatalogRequest): CatalogDecision {
      return JSON.parse(raw.resolveCatalog(JSON.stringify(request))) as CatalogDecision
    },
    assemblePrompt(request: PromptAssembleRequest): PromptSectionItem[] {
      return JSON.parse(raw.assemblePrompt(JSON.stringify(request))) as PromptSectionItem[]
    },
    coreVersion(): string {
      return raw.coreVersion()
    },
  }
}

function loadCoreConstructor(
  modulePath: string,
  platformArch: string,
): new (configJson: string) => RawAnchoredCore {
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
  const Core = findCoreConstructor(loaded)
  if (Core === undefined) {
    throw new NativeUnavailableError(
      `anchored-preset native addon loaded from ${modulePath} does not export AnchoredCore`,
      { expectedPath: modulePath, platformArch, reason: 'invalid-module' },
    )
  }
  return Core
}

function findCoreConstructor(loaded: unknown): (new (configJson: string) => RawAnchoredCore) | undefined {
  if (typeof loaded !== 'object' || loaded === null) return undefined
  const record = loaded as Record<string, unknown>
  if (typeof record['AnchoredCore'] === 'function') {
    return record['AnchoredCore'] as new (configJson: string) => RawAnchoredCore
  }
  const def = record['default']
  if (typeof def === 'object' && def !== null) {
    const nested = (def as Record<string, unknown>)['AnchoredCore']
    if (typeof nested === 'function') {
      return nested as new (configJson: string) => RawAnchoredCore
    }
  }
  return undefined
}

function boundedMessage(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error)
  return message.length <= 500 ? message : `${message.slice(0, 499)}…`
}
