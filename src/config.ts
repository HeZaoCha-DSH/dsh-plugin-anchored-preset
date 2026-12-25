/**
 * Schemastery configuration schema and CoreConfig v2 serializer for `dsh-anchored-preset`.
 */

import Schema from '@deepseek-ai/schemastery'

export const CONFIG_SCHEMA_VERSION = 2

export const DEFAULT_MAX_CLASSIFY_BYTES = 32_768
export const MIN_MAX_CLASSIFY_BYTES = 256
export const MAX_MAX_CLASSIFY_BYTES = 1_048_576

/** User-facing plugin configuration validated by Cordis via Schemastery. */
export interface Config {
  /** Promote the session to the full catalog on `turn/end` even if Turn 1 called zero tools. */
  promoteOnTurnEnd: boolean
  /** Preserve `plan:*`, `team:*`, PTC, structured-output, `complete`, `replacement`, and `retire` sections on Turn 1. */
  preserveGuardrailSections: boolean
  /** Suppress optional dynamic runtime contexts via `suppressRuntimeContext()` once anchored. */
  clearOptionalContexts: boolean
  /** Automatically detect Full-Power ("满血模式") prompts on user messages. */
  fullPowerAutoDetect: boolean
  /** Maximum UTF-8 bytes inspected from the first user prompt during classification. */
  maxClassifyBytes: number
  /** Skip subagent child sessions (`header.origin === 'subagent'`). */
  skipSubagents: boolean
  /** Preset IDs to anchor when `agentPresets` is active; empty array anchors all non-PTC presets. */
  targetPresets: string[]
  /** Emit zero-secret diagnostic summaries (`mode`, tool counts, fallback reason) via `ctx.logger.debug`. */
  debug: boolean
}

export const Config: Schema<Config> = Schema.object({
  promoteOnTurnEnd: Schema.boolean()
    .default(true)
    .description('Promote the session to the full tool catalog on turn/end even if Turn 1 executed zero tool calls.'),
  preserveGuardrailSections: Schema.boolean()
    .default(true)
    .description('Preserve plan, team, PTC, structured-output, and retirement guardrail sections during Turn-1 anchoring.'),
  clearOptionalContexts: Schema.boolean()
    .default(true)
    .description('Suppress optional dynamic runtime contexts once anchored while keeping required contexts.'),
  fullPowerAutoDetect: Schema.boolean()
    .default(true)
    .description('Automatically activate Full-Power mode when prompts explicitly request unlimited tokens or maximum quality.'),
  maxClassifyBytes: Schema.natural()
    .min(MIN_MAX_CLASSIFY_BYTES)
    .max(MAX_MAX_CLASSIFY_BYTES)
    .default(DEFAULT_MAX_CLASSIFY_BYTES)
    .description('Maximum UTF-8 prefix bytes inspected from the first user message during classification.'),
  skipSubagents: Schema.boolean()
    .default(true)
    .description('Skip subagent child sessions (header.origin === "subagent") so delegated personas and toolsets stay untouched.'),
  targetPresets: Schema.array(Schema.string())
    .default(['anchored'])
    .description('Preset IDs to anchor when agentPresets is active; empty array anchors all non-PTC presets.'),
  debug: Schema.boolean()
    .default(false)
    .description('Log concise zero-secret anchor diagnostics (mode, tool counts, fallback reason) via ctx.logger.debug.'),
})

/** Exact JSON contract consumed by Rust `CoreConfig::from_json` (v2). */
export interface CoreConfigJson {
  readonly schemaVersion: 2
  readonly promoteOnTurnEnd: boolean
  readonly preserveGuardrailSections: boolean
  readonly suppressOptionalContexts: boolean
  readonly fullPowerAutoDetect: boolean
  readonly maxClassifyBytes: number
  readonly preservedSectionOrders: readonly number[]
}

/** Serialize validated Schemastery config and host-resolved section orders into CoreConfig v2 JSON. */
export function toCoreConfig(config: Config, preservedSectionOrders: readonly number[]): string {
  const payload: CoreConfigJson = {
    schemaVersion: CONFIG_SCHEMA_VERSION,
    promoteOnTurnEnd: config.promoteOnTurnEnd,
    preserveGuardrailSections: config.preserveGuardrailSections,
    suppressOptionalContexts: config.clearOptionalContexts,
    fullPowerAutoDetect: config.fullPowerAutoDetect,
    maxClassifyBytes: config.maxClassifyBytes,
    preservedSectionOrders: [...preservedSectionOrders],
  }
  return JSON.stringify(payload)
}
