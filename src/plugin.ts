/**
 * Cordis lifecycle adapter connecting DeepSeek Harness host services to `AnchoredEngine`.
 *
 * Compatible with DSH 0.2.2-rc.* (`ctx.tools.definitions(agent)`) and 0.2.3+ (`ctx.tools.getAll(agent)`).
 */

import { z } from 'zod'
import { resolveConfig, type PluginConfig } from './config.js'
import {
  ANCHOR_MODES,
  createAnchoredEngine,
  type AnchorMode,
  type AnchoredEngine,
  type LoadNativeCoreOptions,
  type PromptSectionItem,
  type SessionAnchorState,
  type SessionEventInput,
} from './native.js'

export const name = 'anchored-tool-bootstrap'
export const inject = ['systemPrompt', 'tools', 'sessionProjections'] as const

const PROJECTION_KEY = 'agentOfficeAnchoredBootstrap'
const PROJECTION_STATE_VERSION = 2

const FOLDABLE_EVENT_TYPES = new Set([
  'user/message',
  'tool/call',
  'tool/ptc-dispatch-start',
  'tool/ptc-dispatch',
  'turn/end',
])

export interface HostToolSummary {
  readonly name: string
}

export interface HostScopedTools {
  restrict(filter: { allow?: readonly string[]; deny?: readonly string[] }): () => void
}

export interface HostToolsService {
  getAll?(scope?: unknown): readonly HostToolSummary[]
  definitions?(scope?: unknown): readonly HostToolSummary[]
}

export interface HostSession {
  readonly id: string
}

export interface HostAgentContext {
  get(name: 'tools'): HostScopedTools | undefined
}

export interface HostAgent {
  readonly session: HostSession
  readonly ctx: HostAgentContext
  readonly options?: {
    readonly model?: string
  }
}

export interface HostUserMessage {
  readonly source?: { readonly kind?: string }
  readonly content?: readonly unknown[]
  readonly message?: {
    readonly source?: { readonly kind?: string }
    readonly content?: readonly unknown[]
  }
}

export interface HostSessionEvent {
  readonly type: string
  readonly data?: unknown
}

export interface HostPromptPresentation {
  readonly sections: readonly PromptSectionItem[]
  readonly contexts: readonly unknown[]
  readonly variables: Record<string, string | undefined>
}

export interface HostAssembleContext {
  readonly agent?: HostAgent
  readonly session?: HostSession
  readonly modelSelection?: {
    readonly provider?: string
    readonly model?: string
  }
}

export interface HostProjectionHandle<S> {
  stateOf(session: HostSession): S
}

export interface HostContext {
  readonly tools: HostToolsService
  readonly sessionProjections: {
    register<S>(definition: {
      key: string
      stateVersion: number
      stateSchema: unknown
      init: () => S
      apply: (state: S, event: HostSessionEvent) => S
    }): Promise<HostProjectionHandle<S>>
  }
  readonly logger?: {
    warn?: (message: string) => void
  }
  get?(serviceName: string): unknown
  on(
    event: 'agent/created',
    listener: (payload: { agent: HostAgent }) => void,
    options?: { global?: boolean },
  ): () => void
  on(
    event: 'agent/inbox/claimed',
    listener: (payload: { agent: HostAgent; message: HostUserMessage; turn?: number }) => void,
    options?: { global?: boolean },
  ): () => void
  on(
    event: 'agent/disposed',
    listener: (payload: { agent: HostAgent }) => void,
    options?: { global?: boolean },
  ): () => void
  on(
    event: 'session/event',
    listener: (session: HostSession, event: HostSessionEvent) => void,
    options?: { global?: boolean },
  ): () => void
  on(
    event: 'system-prompt/assemble',
    listener: (
      assembly: HostPromptPresentation,
      context: HostAssembleContext,
      next: () => Promise<HostPromptPresentation>,
    ) => Promise<HostPromptPresentation>,
  ): () => void
  effect(factory: () => () => void, label?: string): () => void
}

interface LiveSessionAnchor {
  agent: HostAgent
  mode: AnchorMode
  promoted: boolean
  release?: (() => void) | undefined
}

/** Extract plain text from a DSH `user/message` payload or claimed inbox message. */
export function extractMessageText(raw: unknown): { sourceKind: string | null; text: string } {
  if (typeof raw !== 'object' || raw === null) {
    return { sourceKind: null, text: '' }
  }
  const record = raw as Record<string, unknown>
  const nested =
    typeof record['message'] === 'object' && record['message'] !== null
      ? (record['message'] as Record<string, unknown>)
      : record
  const source =
    typeof nested['source'] === 'object' && nested['source'] !== null
      ? (nested['source'] as Record<string, unknown>)
      : typeof record['source'] === 'object' && record['source'] !== null
        ? (record['source'] as Record<string, unknown>)
        : undefined
  const sourceKind = typeof source?.['kind'] === 'string' ? source['kind'] : null
  const content = Array.isArray(nested['content']) ? nested['content'] : []
  const parts: string[] = []
  for (const block of content) {
    if (typeof block === 'string') {
      parts.push(block)
    } else if (typeof block === 'object' && block !== null) {
      const text = (block as Record<string, unknown>)['text']
      if (typeof text === 'string' && text.length > 0) {
        parts.push(text)
      }
    }
  }
  return { sourceKind, text: parts.join(' ') }
}

/** Normalize a host session event for the Rust FSM folder. */
export function normalizeSessionEvent(event: HostSessionEvent): SessionEventInput {
  if (event.type !== 'user/message') {
    return { eventType: event.type }
  }
  const extracted = extractMessageText(event.data)
  return {
    eventType: event.type,
    sourceKind: extracted.sourceKind,
    text: extracted.text,
  }
}

function listAvailableTools(toolsService: HostToolsService, agent: HostAgent): string[] {
  const entries =
    typeof toolsService.getAll === 'function'
      ? toolsService.getAll(agent)
      : typeof toolsService.definitions === 'function'
        ? toolsService.definitions(agent)
        : []
  return entries.map((entry) => entry.name)
}

function isPlanModeActive(ctx: HostContext, agent: HostAgent): boolean {
  try {
    const planMode = ctx.get?.('planMode') as
      | { get?: (target: HostAgent) => { active?: boolean; pending?: boolean } }
      | undefined
    const status = planMode?.get?.(agent)
    if (status === undefined) return false
    return Boolean(status.pending ?? status.active)
  } catch {
    return false
  }
}

function isTeamModeActive(ctx: HostContext, agent: HostAgent): boolean {
  try {
    const agentTeams = ctx.get?.('agentTeams') as
      | { isEnabled?: (target: HostAgent) => boolean }
      | undefined
    return Boolean(agentTeams?.isEnabled?.(agent))
  } catch {
    return false
  }
}

export interface ApplyWithEngineOptions {
  engine?: AnchoredEngine
  nativeOptions?: LoadNativeCoreOptions
}

/** Mount `@harnessagent/anchored-preset` with an optional pre-built engine (used in unit tests). */
export async function applyWithEngine(
  ctx: HostContext,
  rawConfig: PluginConfig = {},
  options: ApplyWithEngineOptions = {},
): Promise<void> {
  const config = resolveConfig(rawConfig)
  const engine = options.engine ?? createAnchoredEngine(config, options.nativeOptions)

  const stateSchema = z.object({
    mode: z.enum(ANCHOR_MODES).nullable(),
    promoted: z.boolean(),
  })

  const history = await ctx.sessionProjections.register<SessionAnchorState>({
    key: PROJECTION_KEY,
    stateVersion: PROJECTION_STATE_VERSION,
    stateSchema,
    init: () => ({ mode: null, promoted: false }),
    apply(state, event) {
      if (!FOLDABLE_EVENT_TYPES.has(event.type)) return state
      return engine.foldEvent(state, normalizeSessionEvent(event))
    },
  })

  const sessions = new Map<string, LiveSessionAnchor>()

  function applyCatalogRestriction(agent: HostAgent, state: LiveSessionAnchor): void {
    state.release?.()
    state.release = undefined
    if (state.promoted) return

    const availableTools = listAvailableTools(ctx.tools, agent)
    const decision = engine.resolveCatalog({
      mode: state.mode,
      promoted: state.promoted,
      availableTools,
      planActive: isPlanModeActive(ctx, agent),
      teamActive: isTeamModeActive(ctx, agent),
    })
    state.mode = decision.effectiveMode
    if (decision.restrictAllow === null) return

    try {
      const scopedTools = agent.ctx.get('tools')
      if (scopedTools !== undefined) {
        state.release = scopedTools.restrict({ allow: decision.restrictAllow })
      }
    } catch {
      ctx.logger?.warn?.('anchored-preset: unable to restrict Turn-1 tools; falling back to full catalog')
    }
  }

  function classifyClaimedMessage(claimed: HostUserMessage | undefined): AnchorMode | null {
    if (claimed === undefined) return null
    const { sourceKind, text } = extractMessageText(claimed)
    if (sourceKind !== 'user') return null
    const trimmed = text.trim()
    if (trimmed.length === 0) return null
    return engine.classify(trimmed).mode
  }

  function prepare(agent: HostAgent, claimed?: HostUserMessage): void {
    const session = agent.session
    const existing = sessions.get(session.id)
    if (existing !== undefined) {
      existing.agent = agent
      return
    }
    const previous = history.stateOf(session)
    const mode = previous.mode ?? classifyClaimedMessage(claimed)
    if (mode === null) return

    const live: LiveSessionAnchor = {
      agent,
      mode,
      promoted: previous.promoted,
    }
    sessions.set(session.id, live)
    applyCatalogRestriction(agent, live)
  }

  ctx.on('agent/created', ({ agent }) => {
    prepare(agent)
  })

  ctx.on('agent/inbox/claimed', ({ agent, message }) => {
    prepare(agent, message)
  })

  ctx.on(
    'session/event',
    (session, event) => {
      const state = sessions.get(session.id)
      if (state === undefined || state.promoted) return

      if (event.type === 'plan/mode' || event.type === 'team/mode') {
        applyCatalogRestriction(state.agent, state)
        return
      }

      if (!FOLDABLE_EVENT_TYPES.has(event.type)) return
      const next = engine.foldEvent(
        { mode: state.mode, promoted: state.promoted },
        normalizeSessionEvent(event),
      )
      if (next.mode !== null) state.mode = next.mode
      if (next.promoted) {
        state.release?.()
        state.release = undefined
        state.promoted = true
      }
    },
    { global: true },
  )

  ctx.on(
    'agent/disposed',
    ({ agent }) => {
      const state = sessions.get(agent.session.id)
      state?.release?.()
      sessions.delete(agent.session.id)
    },
    { global: true },
  )

  ctx.effect(() => () => {
    for (const state of sessions.values()) {
      state.release?.()
    }
    sessions.clear()
  }, 'anchored-preset: release restrictions')

  ctx.on('system-prompt/assemble', async (_assembly, context, next) => {
    const assembled = await next()
    const sessionId = context.agent?.session.id ?? context.session?.id
    if (sessionId === undefined) return assembled
    const state = sessions.get(sessionId)
    if (state === undefined || (!state.promoted && state.release === undefined)) {
      return assembled
    }
    const modelId = context.modelSelection?.model ?? context.agent?.options?.model
    const sections = engine.assemblePrompt({
      mode: state.mode,
      promoted: state.promoted,
      restricted: state.release !== undefined,
      ...(modelId === undefined ? {} : { modelId }),
      sections: assembled.sections,
    })
    return {
      ...assembled,
      sections,
      contexts: config.clearOptionalContexts ? [] : assembled.contexts,
    }
  })
}

/** Standard Cordis plugin entrypoint. */
export async function apply(ctx: HostContext, config: PluginConfig = {}): Promise<void> {
  await applyWithEngine(ctx, config)
}
