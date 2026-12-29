/**
 * Thin Cordis lifecycle shell connecting DeepSeek Harness host services to Rust `AnchoredRuntime`.
 */

import type { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'
import type { PlanModeController } from '@deepseek-ai/dsh-plan-mode'
import { scopeOf, scopeParentOf, type ScopeKey } from '@deepseek-ai/dsh-scope'
import type { Session, SessionEvent } from '@deepseek-ai/dsh-session'
import '@deepseek-ai/dsh-session-projection'
import type { AssembledSection, PromptPresentation } from '@deepseek-ai/dsh-system-prompt'
import '@deepseek-ai/dsh-tools'
import { z } from 'zod'
import { Config, toCoreConfig } from './config.js'
import {
  ANCHOR_MODES,
  loadAnchoredRuntime,
  type AnchoredRuntimeBinding,
  type Directive,
  type HostFacts,
  type LoadNativeCoreOptions,
  type ProjectionState,
  type SectionInput,
} from './native.js'

export const name = 'anchored-tool-bootstrap'
export const inject = ['systemPrompt', 'tools', 'sessionProjections'] as const
export { Config }

const PROJECTION_KEY = 'agentOfficeAnchoredBootstrap'
const PROJECTION_STATE_VERSION = 2
const FULL_POWER_SYMBOL = Symbol.for('dsh.harness.fullPowerSessions')
const MAX_SHARED_FULL_POWER_SESSIONS = 256

interface SharedFullPowerEntry {
  enabled: boolean
  source: 'intent' | 'command' | 'config'
  updatedAt: number
}

function getSharedFullPowerMap(): Map<string, SharedFullPowerEntry> {
  const g = globalThis as Record<symbol, unknown>
  let map = g[FULL_POWER_SYMBOL]
  if (!(map instanceof Map)) {
    map = new Map<string, SharedFullPowerEntry>()
    g[FULL_POWER_SYMBOL] = map
  }
  return map as Map<string, SharedFullPowerEntry>
}

function syncSharedFullPower(sessionId: string, enabled: boolean, source: 'intent' | 'command' | 'config'): void {
  const map = getSharedFullPowerMap()
  const existing = map.get(sessionId)
  if (existing?.source === 'command' && source === 'intent') return
  if (map.has(sessionId)) map.delete(sessionId)
  while (map.size >= MAX_SHARED_FULL_POWER_SESSIONS) {
    const oldest = map.keys().next().value
    if (oldest === undefined) break
    map.delete(oldest)
  }
  map.set(sessionId, { enabled, source, updatedAt: Date.now() })
}

const ANCHORED_WORKFLOW_POLICY = [
  'Turn-1 grounding: Emit initial targeted read/search tool calls (`read`, `glob`, `grep`, `stride_context_pack`, `stride_outline`) early rather than stalling in long ungrounded pre-reasoning.',
  'Native tool discipline: Prefer native structured tools (`read`, `glob`, `grep`, `edit`, `write`, `stride_*`) over spawning `pwsh`/`bash` shells just to read files or search text.',
  'Subagent model & prompt contract: NEVER pass `reasoning_effort` to `subagent` unless you also pass explicit `provider` + `model` verified via `list_subagent_models` in the current session; omit overrides to inherit safe defaults. Structure every `subagent` prompt cleanly (`[Objective]`, `[Scoped Files/Context]`, `[Allowed Tools & Constraints]`, `[Expected Output]`, target 5-15 steps).',
  'Delegation & team policy: Keep the root session focused on architecture, synthesis, and final verification. Handle trivial single-file edits directly; whenever 2+ independent read-only investigations, module implementations, test tracks, or reviews exist — or when team mode (`team_task_*`) is enabled — decompose work on the task board (`team_task_create`) and spawn parallel bounded subagents (`subagent`).',
  'Progress & search hygiene: Maintain `todo_write` / `team_task_update` / `timeline_tasks` milestones every 8-10 steps (or at phase transitions) and call `update_goal` before concluding the active goal round. On large repositories, scope `glob` to target subdirectories or use `stride_context_pack` / `stride_outline`.',
].join('\n')

const stateSchema = z.object({
  mode: z.enum(ANCHOR_MODES).nullable(),
  promoted: z.boolean(),
  fullPower: z.boolean().optional(),
})

interface SessionHandles {
  agent: Agent
  restriction?: (() => void) | undefined
  suppression?: (() => void) | undefined
  agentEffect?: (() => void) | undefined
}

export interface ApplyOptions {
  runtime?: AnchoredRuntimeBinding
  nativeOptions?: LoadNativeCoreOptions
}

function readPlanActive(ctx: Context, agent: Agent): boolean {
  try {
    const planMode = ctx.get('planMode') as PlanModeController | undefined
    const status = planMode?.get(agent)
    if (status === undefined) return false
    return Boolean(status.pending ?? status.active)
  } catch {
    return false
  }
}

function isEligibleAgent(ctx: Context, agent: Agent, config: Config): boolean {
  if (config.skipSubagents) {
    if (agent.session.header?.origin === 'subagent') return false
  }
  if (config.targetPresets.length > 0) {
    const registry = ctx.get('agentPresets') as
      | { composedPreset?: (c: Context) => string | undefined; presetForSession?: (s: Session) => string | null }
      | undefined
    if (registry !== undefined) {
      const presetId = registry.composedPreset?.(agent.ctx) ?? registry.presetForSession?.(agent.session)
      if (presetId === undefined || presetId === null || !config.targetPresets.includes(presetId)) {
        return false
      }
    }
  }
  return true
}

function listToolNames(tools: unknown, scope?: ScopeKey): string[] {
  const svc = tools as {
    getAll?: (s?: ScopeKey) => readonly { name: string }[]
    definitions?: (s?: ScopeKey) => readonly { name: string }[]
  }
  const list =
    typeof svc.getAll === 'function'
      ? svc.getAll(scope)
      : typeof svc.definitions === 'function'
        ? svc.definitions(scope)
        : []
  return list.map((tool) => tool.name)
}

function collectFacts(ctx: Context, agent: Agent, skipTools = false): HostFacts {
  const planActive = readPlanActive(ctx, agent)
  if (skipTools) {
    return { visibleTools: [], inheritedTools: [], planActive }
  }
  const visibleTools = listToolNames(ctx.tools, agent)
  const parentScope = scopeParentOf(agent) ?? scopeOf(ctx)
  let inheritedTools: string[] = []
  try {
    inheritedTools = listToolNames(ctx.tools, parentScope)
  } catch {
    inheritedTools = []
  }
  return {
    visibleTools,
    inheritedTools,
    planActive,
  }
}

function warn(ctx: Context, message: string): void {
  try {
    const logger = ctx.logger?.('anchored-preset')
    if (logger !== undefined) {
      logger.warn(message)
      return
    }
  } catch {
    // Fall back to console if logger service is unavailable.
  }
  console.warn(message)
}

function debugLog(ctx: Context, config: Config, message: string): void {
  if (!config.debug) return
  try {
    const logger = ctx.logger?.('anchored-preset') as { debug?: (msg: string) => void } | undefined
    logger?.debug?.(message)
  } catch {
    // Diagnostics must never affect execution.
  }
}

function executeDirective(
  ctx: Context,
  rt: AnchoredRuntimeBinding,
  handles: Map<string, SessionHandles>,
  agent: Agent,
  directive: Directive,
): void {
  const sessionId = agent.session.id
  const entry = handles.get(sessionId)

  if (directive.releaseRestriction && entry !== undefined) {
    entry.restriction?.()
    entry.restriction = undefined
  }

  if (directive.restrictAllow !== undefined && directive.restrictAllow !== null && entry !== undefined) {
    entry.restriction?.()
    entry.restriction = undefined
    try {
      // `agent.ctx` is minted by `createScope` whose backing fiber has no `inject` list;
      // use `agent.ctx.get(...)` so Cordis binds the scope without throwing an inject guard error.
      const scopedTools = agent.ctx.get('tools')
      if (scopedTools === undefined) {
        throw new Error('scoped tools service unavailable')
      }
      entry.restriction = scopedTools.restrict({ allow: directive.restrictAllow })
    } catch {
      warn(ctx, 'anchored-preset: unable to restrict Turn-1 tools; falling back to full catalog')
      const rollback = rt.reportRestrictFailed(sessionId)
      if (rollback.suppressContexts === false) {
        entry.suppression?.()
        entry.suppression = undefined
      }
      return
    }
  }

  if (directive.suppressContexts === true && entry !== undefined) {
    const scopedPrompt = agent.ctx.get('systemPrompt')
    if (scopedPrompt !== undefined) {
      entry.suppression ??= scopedPrompt.suppressRuntimeContext()
    }
  } else if (directive.suppressContexts === false && entry !== undefined) {
    entry.suppression?.()
    entry.suppression = undefined
  }
}

/** Mount `dsh-anchored-preset` with an optional pre-built runtime (used in tests). */
export async function applyWithRuntime(
  ctx: Context,
  config: Config,
  options: ApplyOptions = {},
): Promise<void> {
  // DSH 0.4 removed `STRUCTURED_OUTPUT` from `SECTION_ORDERS`; filter non-finite/undefined orders
  // so Rust `CoreConfig::from_json` never receives `null` inside `Vec<f64>`.
  const preservedOrders = (
    ['PLAN_POLICY', 'TEAM_POLICY', 'PTC_ONLY', 'STRUCTURED_OUTPUT'] as const
  )
    .map((sectionName) => ctx.systemPrompt.getSectionOrder(sectionName))
    .filter((order): order is number => typeof order === 'number' && Number.isFinite(order))
  const rawPersonaOrder = ctx.systemPrompt.getSectionOrder('DEPLOYMENT_PERSONA_PREFIX')
  const personaOrder = typeof rawPersonaOrder === 'number' && Number.isFinite(rawPersonaOrder) ? rawPersonaOrder : 0

  const rt =
    options.runtime ?? loadAnchoredRuntime(toCoreConfig(config, preservedOrders), options.nativeOptions)
  const foldableTypes = new Set(rt.foldableEventTypes())
  const liveTypes = new Set(rt.liveEventTypes())

  const history = await ctx.sessionProjections
    .register<typeof PROJECTION_KEY, ProjectionState>({
      key: PROJECTION_KEY,
      stateVersion: PROJECTION_STATE_VERSION,
      stateSchema,
      init: () => rt.projectionInit(),
      apply(state, event) {
        if (!foldableTypes.has(event.type)) return state
        return rt.projectionApply(state, event) ?? state
      },
    })
    .catch((error: unknown) => {
      rt.dispose()
      throw error
    })

  const handles = new Map<string, SessionHandles>()

  // Sessions where a `command`/`config` shared-map decision was pushed into the runtime.
  // If that shared entry later disappears (legacy `delete`, e.g. `/token-guard turbo auto`),
  // the runtime must be explicitly restored to standard mode instead of staying Full-Power.
  const externalFullPowerApplied = new Set<string>()

  function cleanupSession(sessionId: string): void {
    const map = getSharedFullPowerMap()
    if (map.get(sessionId)?.source === 'intent') {
      map.delete(sessionId)
    }
    externalFullPowerApplied.delete(sessionId)
    const entry = handles.get(sessionId)
    if (entry !== undefined) {
      handles.delete(sessionId)
      entry.restriction?.()
      entry.restriction = undefined
      entry.suppression?.()
      entry.suppression = undefined
      const disposeAgentEffect = entry.agentEffect
      entry.agentEffect = undefined
      disposeAgentEffect?.()
    }
    try {
      rt.disposeSession(sessionId)
    } catch {
      // Runtime may already be disposed during plugin teardown.
    }
  }

  function guard(label: string, fn: () => void): void {
    try {
      fn()
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error)
      warn(ctx, `anchored-preset: ${label} failed: ${detail}`)
    }
  }

  function prepare(agent: Agent, claimed?: object): void {
    if (!isEligibleAgent(ctx, agent, config)) return
    const existing = handles.get(agent.session.id)
    if (existing !== undefined) {
      existing.agent = agent
      return
    }
    const persisted = history.stateOf(agent.session)
    if (persisted.mode === null && claimed === undefined) return

    const facts = collectFacts(ctx, agent, persisted.promoted)
    const directive = rt.prepare(agent.session.id, persisted, claimed ?? null, facts)
    if (directive.fullPower !== undefined && directive.fullPower !== null) {
      syncSharedFullPower(agent.session.id, directive.fullPower, 'intent')
    }
    if (
      (directive.effectiveMode !== undefined && directive.effectiveMode !== null) ||
      (directive.restrictAllow !== undefined && directive.restrictAllow !== null) ||
      (directive.suppressContexts !== undefined && directive.suppressContexts !== null)
    ) {
      const entry: SessionHandles = { agent }
      handles.set(agent.session.id, entry)
      // Dual ownership: if `agent.ctx` disposes without `agent/disposed`, clean up immediately.
      if (typeof agent.ctx.effect === 'function') {
        const dispose = agent.ctx.effect(() => () => cleanupSession(agent.session.id))
        entry.agentEffect = () => {
          void dispose()
        }
      }
      executeDirective(ctx, rt, handles, agent, directive)
      const sharedEntry = getSharedFullPowerMap().get(agent.session.id)
      if (
        (sharedEntry?.source === 'command' || sharedEntry?.source === 'config') &&
        typeof rt.setFullPower === 'function'
      ) {
        const overrideDirective = rt.setFullPower(agent.session.id, sharedEntry.enabled)
        if (sharedEntry.enabled) {
          externalFullPowerApplied.add(agent.session.id)
        } else {
          externalFullPowerApplied.delete(agent.session.id)
        }
        executeDirective(ctx, rt, handles, agent, overrideDirective)
      }
      const allowCount = directive.restrictAllow?.length ?? facts.visibleTools.length
      debugLog(
        ctx,
        config,
        `anchored-preset: mode=${directive.effectiveMode ?? 'none'} tools=${facts.visibleTools.length}->${allowCount} fallback=${directive.fallbackReason ?? 'none'}`,
      )
    }
  }

  ctx.on('agent/created', ({ agent }) => {
    guard('agent/created', () => prepare(agent))
  })

  ctx.on('agent/inbox/claimed', ({ agent, message }) => {
    guard('agent/inbox/claimed', () => prepare(agent, message))
  })

  ctx.on(
    'session/event',
    (session: Session, event: SessionEvent) => {
      if (!liveTypes.has(event.type)) return
      const entry = handles.get(session.id)
      if (entry === undefined) return
      guard(`session/event(${event.type})`, () => {
        const outcome = rt.onSessionEvent(session.id, event)
        if (outcome.directive.fullPower !== undefined && outcome.directive.fullPower !== null) {
          syncSharedFullPower(session.id, outcome.directive.fullPower, 'intent')
        }
        executeDirective(ctx, rt, handles, entry.agent, outcome.directive)
        if (outcome.needsFacts) {
          // Lift our own Turn-1 restriction before reading `getAll(agent)` so the new
          // mode's candidate tools are not masked by the previous mode's allowlist.
          entry.restriction?.()
          entry.restriction = undefined
          const directive = rt.reevaluate(session.id, collectFacts(ctx, entry.agent))
          executeDirective(ctx, rt, handles, entry.agent, directive)
        }
      })
    },
    { global: true },
  )

  ctx.on(
    'agent/disposed',
    ({ agent }) => {
      guard('agent/disposed', () => cleanupSession(agent.session.id))
    },
    { global: true },
  )

  ctx.on(
    'session/disposed',
    (session: Session) => {
      guard('session/disposed', () => cleanupSession(session.id))
    },
    { global: true },
  )

  ctx.on('system-prompt/assemble', async (_assembly: PromptPresentation, context, next) => {
    const assembled = await next()
    const agent = context.agent
    if (agent === undefined) return assembled

    if (!handles.has(agent.session.id)) {
      guard('assemble/hydrate', () => prepare(agent))
    }
    if (!handles.has(agent.session.id)) return assembled

    const sharedEntry = getSharedFullPowerMap().get(agent.session.id)
    guard('assemble/fullPowerSync', () => {
      if (sharedEntry?.source === 'command' || sharedEntry?.source === 'config') {
        if (typeof rt.setFullPower !== 'function') return
        const overrideDirective = rt.setFullPower(agent.session.id, sharedEntry.enabled)
        if (sharedEntry.enabled) {
          externalFullPowerApplied.add(agent.session.id)
        } else {
          externalFullPowerApplied.delete(agent.session.id)
        }
        executeDirective(ctx, rt, handles, agent, overrideDirective)
        return
      }
      // Legacy `/token-guard turbo auto` deletes the shared entry instead of writing
      // `{ enabled: false, source: 'config' }`; restore standard mode explicitly so the
      // runtime never stays stuck in Full-Power (and re-suppresses runtime contexts).
      if (sharedEntry === undefined && externalFullPowerApplied.has(agent.session.id)) {
        if (typeof rt.setFullPower === 'function') {
          const restoreDirective = rt.setFullPower(agent.session.id, false)
          executeDirective(ctx, rt, handles, agent, restoreDirective)
        }
        externalFullPowerApplied.delete(agent.session.id)
      }
    })

    const modelId = context.modelSelection?.model ?? agent.options.model
    const sectionViews: SectionInput[] = assembled.sections.map((section) => ({
      name: section.name,
      order: section.order,
      hasText: /\S/.test(section.text),
      complete: section.complete,
      replacement: section.replacement,
      retire: section.retire,
    }))
    let plan: ReturnType<AnchoredRuntimeBinding['assemblePrompt']>
    try {
      plan = rt.assemblePrompt(
        agent.session.id,
        modelId,
        readPlanActive(ctx, agent),
        sectionViews,
      )
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error)
      warn(ctx, `anchored-preset: system-prompt/assemble failed: ${detail}`)
      return assembled
    }
    if (plan === null) return assembled

    const personaSection: AssembledSection = {
      name: 'anchored-persona',
      order: personaOrder,
      text: `${plan.personaText}\n\n${ANCHORED_WORKFLOW_POLICY}`,
      interpolate: false,
    }
    const beforePersona: AssembledSection[] = []
    const afterPersona: AssembledSection[] = []
    for (const index of plan.keep) {
      const section = assembled.sections[index]
      if (section === undefined) continue
      if (typeof section.order === 'number' && section.order < personaOrder) {
        beforePersona.push(section)
      } else {
        afterPersona.push(section)
      }
    }
    return {
      ...assembled,
      sections: [...beforePersona, personaSection, ...afterPersona],
    }
  })

  ctx.effect(() => () => {
    for (const sessionId of Array.from(handles.keys())) {
      cleanupSession(sessionId)
    }
    rt.dispose()
  }, 'anchored-preset: release restrictions and native runtime')
}

/** Standard Cordis plugin entrypoint. */
export async function apply(ctx: Context, config: Config): Promise<void> {
  await applyWithRuntime(ctx, config)
}
