/**
 * Thin Cordis lifecycle shell connecting DeepSeek Harness host services to Rust `AnchoredRuntime`.
 */

import type { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'
import type { PlanModeController } from '@deepseek-ai/dsh-plan-mode'
import type { Session, SessionEvent } from '@deepseek-ai/dsh-session'
import '@deepseek-ai/dsh-session-projection'
import type { AssembledSection, PromptAssembly } from '@deepseek-ai/dsh-system-prompt'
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
} from './native.js'

export const name = 'anchored-tool-bootstrap'
export const inject = ['systemPrompt', 'tools', 'sessionProjections'] as const
export { Config }

const PROJECTION_KEY = 'agentOfficeAnchoredBootstrap'
const PROJECTION_STATE_VERSION = 2

const stateSchema = z.object({
  mode: z.enum(ANCHOR_MODES).nullable(),
  promoted: z.boolean(),
})

interface SessionHandles {
  agent: Agent
  restriction?: (() => void) | undefined
  suppression?: (() => void) | undefined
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

function collectFacts(ctx: Context, agent: Agent): HostFacts {
  return {
    visibleTools: ctx.tools.getAll(agent).map((tool) => tool.name),
    inheritedTools: ctx.tools.getAll().map((tool) => tool.name),
    planActive: readPlanActive(ctx, agent),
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

function executeDirective(
  ctx: Context,
  rt: AnchoredRuntimeBinding,
  handles: Map<string, SessionHandles>,
  agent: Agent,
  directive: Directive,
): void {
  const sessionId = agent.session.id
  let entry = handles.get(sessionId)

  if (directive.releaseRestriction && entry !== undefined) {
    entry.restriction?.()
    entry.restriction = undefined
  }

  if (directive.restrictAllow !== null) {
    entry ??= { agent }
    handles.set(sessionId, entry)
    entry.restriction?.()
    entry.restriction = undefined
    try {
      entry.restriction = agent.ctx.tools.restrict({ allow: directive.restrictAllow })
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

  if (directive.suppressContexts === true) {
    entry ??= { agent }
    handles.set(sessionId, entry)
    entry.suppression ??= agent.ctx.systemPrompt.suppressRuntimeContext()
  } else if (directive.suppressContexts === false && entry !== undefined) {
    entry.suppression?.()
    entry.suppression = undefined
  }
}

/** Mount `@harnessagent/anchored-preset` with an optional pre-built runtime (used in tests). */
export async function applyWithRuntime(
  ctx: Context,
  config: Config,
  options: ApplyOptions = {},
): Promise<void> {
  const preservedOrders = (
    ['PLAN_POLICY', 'TEAM_POLICY', 'PTC_ONLY', 'STRUCTURED_OUTPUT'] as const
  ).map((sectionName) => ctx.systemPrompt.getSectionOrder(sectionName))
  const personaOrder = ctx.systemPrompt.getSectionOrder('DEPLOYMENT_PERSONA_PREFIX')

  const rt =
    options.runtime ?? loadAnchoredRuntime(toCoreConfig(config, preservedOrders), options.nativeOptions)
  const foldableTypes = new Set(rt.foldableEventTypes())
  const liveTypes = new Set(rt.liveEventTypes())

  const history = await ctx.sessionProjections.register<typeof PROJECTION_KEY, ProjectionState>({
    key: PROJECTION_KEY,
    stateVersion: PROJECTION_STATE_VERSION,
    stateSchema,
    init: () => rt.projectionInit(),
    apply(state, event) {
      if (!foldableTypes.has(event.type)) return state
      return rt.projectionApply(state, event) ?? state
    },
  })

  const handles = new Map<string, SessionHandles>()

  function guard(label: string, fn: () => void): void {
    try {
      fn()
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error)
      warn(ctx, `anchored-preset: ${label} failed: ${detail}`)
    }
  }

  function prepare(agent: Agent, claimed?: object): void {
    const existing = handles.get(agent.session.id)
    if (existing !== undefined) {
      existing.agent = agent
    }
    const persisted = history.stateOf(agent.session)
    const facts = collectFacts(ctx, agent)
    const directive = rt.prepare(agent.session.id, persisted, claimed ?? null, facts)
    if (
      directive.effectiveMode !== null ||
      directive.restrictAllow !== null ||
      directive.suppressContexts !== null
    ) {
      if (!handles.has(agent.session.id)) {
        handles.set(agent.session.id, { agent })
      }
      executeDirective(ctx, rt, handles, agent, directive)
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
        executeDirective(ctx, rt, handles, entry.agent, outcome.directive)
        if (outcome.needsFacts) {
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
      guard('agent/disposed', () => {
        const directive = rt.disposeSession(agent.session.id)
        executeDirective(ctx, rt, handles, agent, directive)
        handles.delete(agent.session.id)
      })
    },
    { global: true },
  )

  ctx.on('system-prompt/assemble', async (_assembly: PromptAssembly, context, next) => {
    const assembled = await next()
    const agent = context.agent
    if (agent === undefined) return assembled

    const modelId = context.modelSelection?.model ?? agent.options.model
    const plan = rt.assemblePrompt(agent.session.id, modelId, assembled.sections)
    if (plan === null) return assembled

    const personaSection: AssembledSection = {
      name: 'anchored-persona',
      order: personaOrder,
      text: plan.personaText,
      interpolate: false,
    }
    const kept: AssembledSection[] = []
    for (const index of plan.keep) {
      const section = assembled.sections[index]
      if (section !== undefined) {
        kept.push(section)
      }
    }
    return {
      ...assembled,
      sections: [personaSection, ...kept],
    }
  })

  ctx.effect(() => () => {
    for (const entry of handles.values()) {
      entry.restriction?.()
      entry.suppression?.()
    }
    handles.clear()
    rt.dispose()
  }, 'anchored-preset: release restrictions and native runtime')
}

/** Standard Cordis plugin entrypoint. */
export async function apply(ctx: Context, config: Config): Promise<void> {
  await applyWithRuntime(ctx, config)
}
