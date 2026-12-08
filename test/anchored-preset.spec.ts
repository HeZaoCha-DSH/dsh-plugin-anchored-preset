import { describe, expect, it } from 'vitest'
import {
  NativeUnavailableError,
  apply,
  createAnchoredEngine,
  resolveConfig,
  type HostAgent,
  type HostAssembleContext,
  type HostContext,
  type HostPromptPresentation,
  type HostSession,
  type HostSessionEvent,
  type HostUserMessage,
  type SessionAnchorState,
} from '../src/index.js'

interface MockRuntime {
  ctx: HostContext
  activeRestrictions: Map<string, readonly string[] | undefined>
  claimMessage(agent: HostAgent, text: string, sourceKind?: string): void
  emitSessionEvent(session: HostSession, event: HostSessionEvent): void
  assemblePrompt(
    agent: HostAgent,
    presentation: HostPromptPresentation,
    model?: string,
  ): Promise<HostPromptPresentation>
  disposePlugin(): void
}

function createMockRuntime(options: {
  tools?: string[]
  planActive?: boolean
  teamActive?: boolean
  useLegacyDefinitionsApi?: boolean
}): MockRuntime {
  const toolNames = options.tools ?? [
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
    ...(options.planActive ? ['exit_plan_mode'] : []),
    ...(options.teamActive ? ['team_task_create', 'team_task_list', 'team_task_get', 'team_task_update'] : []),
  ]
  const activeRestrictions = new Map<string, readonly string[] | undefined>()
  const projectionStates = new Map<string, SessionAnchorState>()
  let projectionApply: ((state: SessionAnchorState, event: HostSessionEvent) => SessionAnchorState) | undefined
  let projectionInit: (() => SessionAnchorState) | undefined

  const claimedListeners: Array<(payload: { agent: HostAgent; message: HostUserMessage }) => void> = []
  const sessionEventListeners: Array<(session: HostSession, event: HostSessionEvent) => void> = []
  const assembleListeners: Array<
    (
      assembly: HostPromptPresentation,
      context: HostAssembleContext,
      next: () => Promise<HostPromptPresentation>,
    ) => Promise<HostPromptPresentation>
  > = []
  const disposers: Array<() => void> = []

  const toolsService = options.useLegacyDefinitionsApi
    ? {
        definitions: () => toolNames.map((name) => ({ name })),
      }
    : {
        getAll: () => toolNames.map((name) => ({ name })),
      }

  const ctx: HostContext = {
    tools: toolsService,
    sessionProjections: {
      async register<S>(definition: {
        key: string
        stateVersion: number
        stateSchema: unknown
        init: () => S
        apply: (state: S, event: HostSessionEvent) => S
      }) {
        projectionInit = definition.init as unknown as () => SessionAnchorState
        projectionApply = definition.apply as unknown as (
          state: SessionAnchorState,
          event: HostSessionEvent,
        ) => SessionAnchorState
        return {
          stateOf(session: HostSession): S {
            const current = projectionStates.get(session.id) ?? projectionInit!()
            projectionStates.set(session.id, current)
            return current as unknown as S
          },
        }
      },
    },
    get(serviceName: string): unknown {
      if (serviceName === 'planMode' && options.planActive) {
        return { get: () => ({ active: true }) }
      }
      if (serviceName === 'agentTeams' && options.teamActive) {
        return { isEnabled: () => true }
      }
      return undefined
    },
    on(event: string, listener: (...args: never[]) => unknown) {
      if (event === 'agent/inbox/claimed') {
        claimedListeners.push(listener as (payload: { agent: HostAgent; message: HostUserMessage }) => void)
      } else if (event === 'session/event') {
        sessionEventListeners.push(listener as (session: HostSession, event: HostSessionEvent) => void)
      } else if (event === 'system-prompt/assemble') {
        assembleListeners.push(
          listener as (
            assembly: HostPromptPresentation,
            context: HostAssembleContext,
            next: () => Promise<HostPromptPresentation>,
          ) => Promise<HostPromptPresentation>,
        )
      }
      return () => {}
    },
    effect(factory: () => () => void) {
      const dispose = factory()
      disposers.push(dispose)
      return dispose
    },
  }

  return {
    ctx,
    activeRestrictions,
    claimMessage(agent: HostAgent, text: string, sourceKind = 'user') {
      const message: HostUserMessage = {
        source: { kind: sourceKind },
        content: [{ type: 'text', text }],
      }
      for (const listener of claimedListeners) {
        listener({ agent, message })
      }
      const event: HostSessionEvent = { type: 'user/message', data: message }
      const current = projectionStates.get(agent.session.id) ?? projectionInit!()
      projectionStates.set(agent.session.id, projectionApply!(current, event))
      for (const listener of sessionEventListeners) {
        listener(agent.session, event)
      }
    },
    emitSessionEvent(session: HostSession, event: HostSessionEvent) {
      const current = projectionStates.get(session.id) ?? projectionInit!()
      projectionStates.set(session.id, projectionApply!(current, event))
      for (const listener of sessionEventListeners) {
        listener(session, event)
      }
    },
    async assemblePrompt(agent: HostAgent, presentation: HostPromptPresentation, model = 'deepseek-v3.2') {
      let chain = async () => presentation
      for (const listener of assembleListeners) {
        const next = chain
        chain = () =>
          listener(
            presentation,
            {
              agent,
              session: agent.session,
              modelSelection: { provider: 'shugucloud', model },
            },
            next,
          )
      }
      return chain()
    },
    disposePlugin() {
      for (const dispose of disposers) dispose()
    },
  }
}

function makeAgent(sessionId: string, activeRestrictions: Map<string, readonly string[] | undefined>): HostAgent {
  return {
    session: { id: sessionId },
    ctx: {
      get(service: 'tools') {
        if (service !== 'tools') return undefined
        return {
          restrict(filter: { allow?: readonly string[] }) {
            activeRestrictions.set(sessionId, filter.allow)
            return () => {
              activeRestrictions.delete(sessionId)
            }
          },
        }
      },
    },
  }
}

describe('@harnessagent/anchored-preset (Rust N-API + Cordis integration)', () => {
  it('loads the compiled Rust N-API core and classifies multi-signal prompts accurately', () => {
    const engine = createAnchoredEngine(resolveConfig())
    expect(engine.coreVersion()).toBe('0.1.0')

    expect(engine.classify('帮我修复这个接口的 500 报错和 panic').mode).toBe('spec')
    expect(engine.classify('从零创建一个贪吃蛇网页小游戏').mode).toBe('react')
    expect(engine.classify('先出设计方案，不要改代码').mode).toBe('plan')
    expect(engine.classify('联网搜索最新文档 https://nodejs.org').mode).toBe('web_research')
    expect(engine.classify('生成一份季度汇报 .pptx 幻灯片').mode).toBe('office_doc')
    expect(engine.classify('开启子智能体并行委派分析代码').mode).toBe('orchestration')
    expect(engine.classify('打开交互式终端创建 git worktree').mode).toBe('interactive_ops')
    expect(engine.classify('你好！').mode).toBe('weak')
  })

  it('eliminates Turn-2+ tool starvation deadlock when Turn 1 finishes without tool calls', async () => {
    const runtime = createMockRuntime({})
    await apply(runtime.ctx)
    const agent = makeAgent('session-conversational', runtime.activeRestrictions)

    // Turn 1: user greets in prose -> restricted to [pwsh, read]
    runtime.claimMessage(agent, '你好，今天天气怎么样？')
    expect(runtime.activeRestrictions.get('session-conversational')).toEqual(['pwsh', 'read'])

    // Turn 1 ends with prose only (zero tool/call events) -> `turn/end` promotes & releases restriction!
    runtime.emitSessionEvent(agent.session, { type: 'turn/end' })
    expect(runtime.activeRestrictions.has('session-conversational')).toBe(false)

    // Turn 2: full prompt sections return while keeping the stable anchored persona
    const turn2Prompt = await runtime.assemblePrompt(agent, {
      sections: [
        { name: 'harness:identity', order: -1000, text: 'DeepSeek Harness' },
        { name: 'deployment:persona-prefix', order: 0, text: 'Default persona' },
        { name: 'tool:web_search', order: 2000, text: 'Web search instructions' },
      ],
      contexts: [{ name: 'web-surface', text: 'http://127.0.0.1:3080' }],
      variables: {},
    })
    expect(turn2Prompt.sections.map((s) => s.name)).toEqual([
      'anchored-persona',
      'harness:identity',
      'tool:web_search',
    ])
  })

  it('preserves Plan Mode guardrails and exit_plan_mode on Turn 1', async () => {
    const runtime = createMockRuntime({ planActive: true })
    await apply(runtime.ctx)
    const agent = makeAgent('session-plan', runtime.activeRestrictions)

    runtime.claimMessage(agent, '帮我从零开发一个新的支付微服务')
    const restricted = runtime.activeRestrictions.get('session-plan')
    expect(restricted).toContain('exit_plan_mode')
    expect(restricted).toContain('ask_user_question')
    expect(restricted).toContain('glob')
    expect(restricted).toContain('grep')

    const turn1Prompt = await runtime.assemblePrompt(agent, {
      sections: [
        { name: 'deployment:persona-prefix', order: 0, text: 'Default' },
        { name: 'plan:policy', order: 500, text: 'You are in plan mode.' },
        { name: 'plan:status', order: 501, text: 'Plan mode is active.' },
        { name: 'tool:write', order: 1200, text: 'Write tool' },
      ],
      contexts: [],
      variables: {},
    })
    expect(turn1Prompt.sections.map((s) => s.name)).toEqual([
      'anchored-persona',
      'plan:policy',
      'plan:status',
    ])
  })

  it('reports actionable NativeUnavailableError when given a missing addon path', () => {
    expect(() =>
      createAnchoredEngine(resolveConfig(), {
        modulePath: 'C:/nonexistent/anchored_core.node',
      }),
    ).toThrowError(NativeUnavailableError)
  })
})
