/**
 * Runtime configuration for `@harnessagent/anchored-preset`.
 */

export const CONFIG_SCHEMA_VERSION = 1

export const DEFAULT_MAX_CLASSIFY_BYTES = 32_768
export const MIN_MAX_CLASSIFY_BYTES = 256
export const MAX_MAX_CLASSIFY_BYTES = 1_048_576

/** Optional user/preset configuration accepted by `apply(ctx, config)`. */
export interface PluginConfig {
  /** Promote the session to the full catalog on `turn/end` even if Turn 1 called zero tools (default: `true`). */
  promoteOnTurnEnd?: boolean
  /** Preserve `plan:policy`, `plan:status`, `team:policy`, `complete`, and `retire` sections on Turn 1 (default: `true`). */
  preserveGuardrailSections?: boolean
  /** Clear optional non-required runtime contexts (`SystemPrompt.refreshContext` keeps required contexts; default: `true`). */
  clearOptionalContexts?: boolean
  /** Maximum UTF-8 bytes inspected from the first user prompt during classification (default: `32768`). */
  maxClassifyBytes?: number
}

/** Validated plugin configuration with defaults materialized. */
export interface ResolvedConfig {
  readonly promoteOnTurnEnd: boolean
  readonly preserveGuardrailSections: boolean
  readonly clearOptionalContexts: boolean
  readonly maxClassifyBytes: number
}

/** Exact JSON contract consumed by Rust `CoreConfig::from_json`. */
export interface CoreConfigJson {
  readonly schemaVersion: 1
  readonly promoteOnTurnEnd: boolean
  readonly preserveGuardrailSections: boolean
  readonly maxClassifyBytes: number
}

/** Validate raw plugin configuration and apply defaults. */
export function resolveConfig(raw: PluginConfig | undefined = {}): ResolvedConfig {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) {
    throw new TypeError('anchored-preset config must be a plain object')
  }
  const allowedKeys = new Set([
    'promoteOnTurnEnd',
    'preserveGuardrailSections',
    'clearOptionalContexts',
    'maxClassifyBytes',
  ])
  for (const key of Object.keys(raw)) {
    if (!allowedKeys.has(key)) {
      throw new Error(`anchored-preset config has unknown key "${key}"`)
    }
  }
  const promoteOnTurnEnd = raw.promoteOnTurnEnd ?? true
  if (typeof promoteOnTurnEnd !== 'boolean') {
    throw new TypeError('anchored-preset config.promoteOnTurnEnd must be a boolean')
  }
  const preserveGuardrailSections = raw.preserveGuardrailSections ?? true
  if (typeof preserveGuardrailSections !== 'boolean') {
    throw new TypeError('anchored-preset config.preserveGuardrailSections must be a boolean')
  }
  const clearOptionalContexts = raw.clearOptionalContexts ?? true
  if (typeof clearOptionalContexts !== 'boolean') {
    throw new TypeError('anchored-preset config.clearOptionalContexts must be a boolean')
  }
  const maxClassifyBytes = raw.maxClassifyBytes ?? DEFAULT_MAX_CLASSIFY_BYTES
  if (
    typeof maxClassifyBytes !== 'number' ||
    !Number.isSafeInteger(maxClassifyBytes) ||
    maxClassifyBytes < MIN_MAX_CLASSIFY_BYTES ||
    maxClassifyBytes > MAX_MAX_CLASSIFY_BYTES
  ) {
    throw new RangeError(
      `anchored-preset config.maxClassifyBytes must be an integer within ${MIN_MAX_CLASSIFY_BYTES}..=${MAX_MAX_CLASSIFY_BYTES}`,
    )
  }
  return {
    promoteOnTurnEnd,
    preserveGuardrailSections,
    clearOptionalContexts,
    maxClassifyBytes,
  }
}

/** Convert a validated TypeScript config into the Rust `CoreConfig` JSON payload. */
export function toCoreConfig(config: ResolvedConfig): CoreConfigJson {
  return {
    schemaVersion: CONFIG_SCHEMA_VERSION,
    promoteOnTurnEnd: config.promoteOnTurnEnd,
    preserveGuardrailSections: config.preserveGuardrailSections,
    maxClassifyBytes: config.maxClassifyBytes,
  }
}
