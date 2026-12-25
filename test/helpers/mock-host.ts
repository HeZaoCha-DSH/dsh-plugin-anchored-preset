import type { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'
import type { Session, SessionEvent } from '@deepseek-ai/dsh-session'
import type { AssembledSection, PromptAssembly, PromptPresentation } from '@deepseek-ai/dsh-system-prompt'
import type { ProjectionState } from '../../src/native.js'

const SECTION_ORDERS: Record<string, number> = {
  HARNESS_IDENTITY: -1000,
  DEPLOYMENT_PERSONA_PREFIX: 0,
  PLAN_POLICY: 500,
  TEAM_POLICY: 600,
  PTC_ONLY: 800,
  STRUCTURED_OUTPUT: 9900,
}

export interface MockHostOptions {
  inheritedTools?: string[]
  agentScopedTools?: string[]
  planActive?: boolean
  throwOnRestrict?: boolean
  throwOnUnscopedGetAll?: boolean
}

export interface MockHost {
  ctx: Context
  activeRestrictions: Map<string, readonly string[] | undefined>
  activeSuppressions: Map<string, number>
  warnings: string[]
  getAllCalls: () => number
  projectionCount: () => number
  seedProjectionState(sessionId: string, state: ProjectionState): void
  setPlanActive(active: boolean): void
  createAgent(sessionId: string, model?: string): Agent
  triggerCreated(agent: Agent): void
  claimMessage(agent: Agent, text: string, sourceKind?: string): void
  emitSessionEvent(session: Session, event: SessionEvent): void
  disposeAgent(agent: Agent): void
  disposeSession(session: Session): void
  assemblePrompt(
    agent: Agent,
    assembly: PromptPresentation,
    modelSelectionModel?: string,
  ): Promise<PromptAssembly>
  disposePlugin(): void
}

export function createMockHost(options: MockHostOptions = {}): MockHost {
  // Mirrors real `dsh-plan-mode`: `exit_plan_mode` is a global `AgentToolRegistry` inclusion
  // (present in unscoped `getAll()`, disclosed per-agent once plan mode is active/entered).
  const baseInherited = options.inheritedTools ?? [
    'pwsh',
    'read',
    'write',
    'edit',
    'glob',
    'grep',
    'web_search',
    'web_fetch',
    'skill',
    'office_render',
    'subagent',
    'subagent_fork',
    'list_subagent_models',
    'wait_agent',
    'workflow',
    'ralph',
    'ask_user_question',
    'todo_write',
    'exit_plan_mode',
  ]
  const agentScopedTools = options.agentScopedTools ?? []
  let planActive = options.planActive ?? false
  let planEntered = planActive
  let totalGetAllCalls = 0

  const activeRestrictions = new Map<string, readonly string[] | undefined>()
  const activeSuppressions = new Map<string, number>()
  const warnings: string[] = []
  const projectionStates = new Map<string, ProjectionState>()
  let registeredProjections = 0

  let projectionInit: ((header: unknown, inherited: number) => ProjectionState) | undefined
  let projectionApply: ((state: ProjectionState, event: SessionEvent) => ProjectionState) | undefined

  const createdListeners: Array<(payload: { agent: Agent }) => void> = []
  const claimedListeners: Array<(payload: { agent: Agent; message: object; turn: number }) => void> = []
  const disposedListeners: Array<(payload: { agent: Agent }) => void> = []
  const sessionDisposedListeners: Array<(session: Session) => void> = []
  const sessionEventListeners: Array<(session: Session, event: SessionEvent) => void> = []
  const assembleListeners: Array<
    (
      assembly: PromptAssembly,
      context: { agent?: Agent; modelSelection?: { model?: string } },
      next: () => Promise<PromptAssembly>,
    ) => Promise<PromptAssembly>
  > = []
  const disposers: Array<() => void> = []

  const ctx = {
    tools: {
      getAll(scope?: Agent) {
        totalGetAllCalls += 1
        if (scope === undefined) {
          if (options.throwOnUnscopedGetAll) {
            throw new Error('ToolRegistryUnavailableError')
          }
          return baseInherited.map((name) => ({ name }))
        }
        const restriction = activeRestrictions.get(scope.session.id)
        const inheritedForAgent = baseInherited.filter((name) => {
          if (name === 'exit_plan_mode' && !planActive && !planEntered) return false
          if (restriction !== undefined && !restriction.includes(name)) return false
          return true
        })
        const merged = [...new Set([...inheritedForAgent, ...agentScopedTools])]
        return merged.map((name) => ({ name }))
      },
    },
    systemPrompt: {
      getSectionOrder(name: string): number {
        return SECTION_ORDERS[name] ?? 0
      },
    },
    sessionProjections: {
      async register(definition: {
        init: (header: unknown, inherited: number) => ProjectionState
        apply: (state: ProjectionState, event: SessionEvent) => ProjectionState
      }) {
        registeredProjections += 1
        projectionInit = definition.init
        projectionApply = definition.apply
        return {
          stateOf(session: Session): ProjectionState {
            const current = projectionStates.get(session.id) ?? projectionInit!({}, 0)
            projectionStates.set(session.id, current)
            return current
          },
          readerFor(session: Session) {
            return () => projectionStates.get(session.id) ?? projectionInit!({}, 0)
          },
          async dispose() {
            registeredProjections = Math.max(0, registeredProjections - 1)
          },
        }
      },
    },
    get(serviceName: string): unknown {
      if (serviceName === 'planMode') {
        return { get: () => ({ active: planActive }) }
      }
      return undefined
    },
    logger() {
      return {
        warn(msg: string) {
          warnings.push(msg)
        },
      }
    },
    on(event: string, listener: (...args: never[]) => unknown) {
      if (event === 'agent/created') {
        createdListeners.push(listener as (payload: { agent: Agent }) => void)
      } else if (event === 'agent/inbox/claimed') {
        claimedListeners.push(listener as (payload: { agent: Agent; message: object; turn: number }) => void)
      } else if (event === 'agent/disposed') {
        disposedListeners.push(listener as (payload: { agent: Agent }) => void)
      } else if (event === 'session/disposed') {
        sessionDisposedListeners.push(listener as (session: Session) => void)
      } else if (event === 'session/event') {
        sessionEventListeners.push(listener as (session: Session, event: SessionEvent) => void)
      } else if (event === 'system-prompt/assemble') {
        assembleListeners.push(
          listener as (
            assembly: PromptAssembly,
            context: { agent?: Agent; modelSelection?: { model?: string } },
            next: () => Promise<PromptAssembly>,
          ) => Promise<PromptAssembly>,
        )
      }
      return () => true
    },
    effect(factory: () => () => void) {
      const dispose = factory()
      disposers.push(dispose)
      return () => Promise.resolve()
    },
  } as unknown as Context

  function createAgent(sessionId: string, model = 'deepseek-v3.2'): Agent {
    const scopedTools = {
      restrict(filter: { allow?: readonly string[] }) {
        if (options.throwOnRestrict) {
          throw new Error('forced restrict failure')
        }
        const allow = filter.allow ?? []
        if (allow.length === 0) {
          throw new Error('empty tool restriction')
        }
        for (const name of allow) {
          if (name === 'run_code' || !baseInherited.includes(name)) {
            throw new Error(`tool "${name}" is not inherited`)
          }
        }
        activeRestrictions.set(sessionId, allow)
        return () => {
          activeRestrictions.delete(sessionId)
        }
      },
    }
    const scopedPrompt = {
      suppressRuntimeContext() {
        activeSuppressions.set(sessionId, (activeSuppressions.get(sessionId) ?? 0) + 1)
        let released = false
        return () => {
          if (released) return
          released = true
          const next = (activeSuppressions.get(sessionId) ?? 1) - 1
          if (next <= 0) activeSuppressions.delete(sessionId)
          else activeSuppressions.set(sessionId, next)
        }
      },
    }

    // Mirrors real Cordis `createScope`: direct property access without `inject` throws!
    const agentCtx = {
      get(serviceName: string) {
        if (serviceName === 'tools') return scopedTools
        if (serviceName === 'systemPrompt') return scopedPrompt
        return undefined
      },
      get tools(): never {
        throw new Error('cannot get property "tools" without inject')
      },
      get systemPrompt(): never {
        throw new Error('cannot get property "systemPrompt" without inject')
      },
    }

    return {
      id: sessionId,
      options: { model },
      session: { id: sessionId } as Session,
      ctx: agentCtx,
    } as unknown as Agent
  }

  return {
    ctx,
    activeRestrictions,
    activeSuppressions,
    warnings,
    getAllCalls: () => totalGetAllCalls,
    projectionCount: () => registeredProjections,
    seedProjectionState(sessionId: string, state: ProjectionState) {
      projectionStates.set(sessionId, state)
    },
    setPlanActive(active: boolean) {
      planActive = active
      if (active) planEntered = true
    },
    createAgent,
    triggerCreated(agent: Agent) {
      for (const listener of createdListeners) {
        listener({ agent })
      }
    },
    claimMessage(agent: Agent, text: string, sourceKind = 'user') {
      const message = {
        source: { kind: sourceKind },
        content: [{ type: 'text', text }],
      }
      for (const listener of claimedListeners) {
        listener({ agent, message, turn: 1 })
      }
      const event = { type: 'user/message', data: message } as unknown as SessionEvent
      const prev = projectionStates.get(agent.session.id) ?? projectionInit!({}, 0)
      projectionStates.set(agent.session.id, projectionApply!(prev, event))
      for (const listener of sessionEventListeners) {
        listener(agent.session, event)
      }
    },
    emitSessionEvent(session: Session, event: SessionEvent) {
      const prev = projectionStates.get(session.id) ?? projectionInit!({}, 0)
      projectionStates.set(session.id, projectionApply!(prev, event))
      for (const listener of sessionEventListeners) {
        listener(session, event)
      }
    },
    disposeAgent(agent: Agent) {
      for (const listener of disposedListeners) {
        listener({ agent })
      }
    },
    disposeSession(session: Session) {
      for (const listener of sessionDisposedListeners) {
        listener(session)
      }
    },
    async assemblePrompt(
      agent: Agent,
      assembly: PromptPresentation,
      modelSelectionModel?: string,
    ) {
      const fullAssembly: PromptAssembly = { ...assembly, tools: [], systemUpdates: () => [] }
      let chain = async () => fullAssembly
      for (const listener of assembleListeners) {
        const next = chain
        chain = () =>
          listener(
            fullAssembly,
            {
              agent,
              ...(modelSelectionModel === undefined ? {} : { modelSelection: { model: modelSelectionModel } }),
            },
            next,
          )
      }
      return chain()
    },
    disposePlugin() {
      for (const dispose of disposers) dispose()
      disposers.length = 0
      createdListeners.length = 0
      claimedListeners.length = 0
      disposedListeners.length = 0
      sessionDisposedListeners.length = 0
      sessionEventListeners.length = 0
      assembleListeners.length = 0
      registeredProjections = 0
    },
  }
}

export function makeSection(
  name: string,
  order: number,
  text: string,
  extra: Partial<AssembledSection> = {},
): AssembledSection {
  return { name, order, text, ...extra }
}
