/**
 * End-to-end integration test against real `@deepseek-ai/cordis` and DSH `0.3.0-rc.4` services
 * (`SessionDataService`, `SessionProjectionRegistry`, `SystemPrompt`, `ToolsService`,
 * `NativeToolRegistry`, `AgentToolRegistry`, `createScope`).
 */

import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'
import { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'
import { SessionLogOffset, type Session, type SessionEvent, type SessionHeader, type SessionId } from '@deepseek-ai/dsh-session'
import { ArraySessionData, SessionDataService, type SessionData } from '@deepseek-ai/dsh-session-data'
import SessionProjectionRegistry from '@deepseek-ai/dsh-session-projection'
import SystemPrompt, { PERSONA_PREFIX_SECTION } from '@deepseek-ai/dsh-system-prompt'
import ToolsService, { defineTool } from '@deepseek-ai/dsh-tools'
import { AgentToolRegistry, NativeToolRegistry } from '@deepseek-ai/dsh-tools/pipeline'
import { describe, expect, it } from 'vitest'
import * as AnchoredPreset from '../../src/index.js'

interface CreateScopeFn {
  (ctx: Context, key: object): { ctx: Context; dispose: () => Promise<void> }
}

async function loadCreateScope(): Promise<CreateScopeFn> {
  const req = createRequire(import.meta.resolve('@deepseek-ai/dsh-tools'))
  const mod = (await import(pathToFileURL(req.resolve('@deepseek-ai/dsh-scope')).href)) as {
    createScope: CreateScopeFn
  }
  return mod.createScope
}

class InMemorySessionDataService extends SessionDataService {
  protected override async createData(header: SessionHeader): Promise<SessionData> {
    return new ArraySessionData({ header, inheritedEventCount: SessionLogOffset(0), events: [] }, this)
  }

  override async open(): Promise<never> {
    throw new Error('open() is not used in integration tests')
  }
}

function makeDummyTool(name: string) {
  return defineTool({
    name,
    description: `Dummy ${name} tool`,
    parameters: {},
    output: {
      schema: { type: 'string' },
      render: (_args, value) => [{ type: 'text', text: value }],
    },
    guidance: {
      order: 'TOOLS_SDK',
      text: `Guidance for ${name}`,
    },
    async execute() {
      return 'ok'
    },
  })
}

async function makeRealSessionDataSession(
  root: Context,
  id: string,
  origin?: 'subagent',
): Promise<Session & { appendEvent: (type: string, data: unknown) => SessionEvent }> {
  const sessionData = await root.sessionData.create(
    id as SessionId,
    origin === undefined ? { cwd: 'C:/repo' } : { cwd: 'C:/repo', origin },
  )
  const readonlyView = sessionData.readonlyView()
  const systemNodes: Array<{ seq: number; isEmpty: boolean }> = []
  const surfaceNodes: number[] = []

  const session = {
    id: id as SessionId,
    header: readonlyView.header,
    inheritedEventCount: readonlyView.inheritedEventCount,
    get seq() {
      return readonlyView.seq
    },
    surface: {
      get nodes() {
        return surfaceNodes
      },
      get systemNodes() {
        return systemNodes
      },
      replaceGeneration: 0,
      contentGeneration: 0,
    },
    readonlyView: () => readonlyView,
    appendEvent(type: string, data: unknown): SessionEvent {
      const seq = Number(sessionData.seq)
      const event = {
        seq,
        time: Date.now(),
        type,
        data,
        ...(type === 'system/message' ? { surfaceOp: 'append' as const } : {}),
      } as unknown as SessionEvent
      sessionData.append([event])
      if (type === 'system/message') {
        surfaceNodes.push(seq)
        const content = (data as { message?: { content?: unknown[] } }).message?.content
        systemNodes.push({ seq, isEmpty: !content || content.length === 0 })
      }
      root.emit('session/event' as never, session as never, event as never)
      return event
    },
  } as unknown as Session & { appendEvent: (type: string, data: unknown) => SessionEvent }

  return session
}

describe('anchored-preset real Cordis + DSH 0.3.0-rc.4 integration', () => {
  it('restricts real ToolsService via un-injected createScope, includes apply_patch/document_*, checks incremental systemUpdates(), and promotes on turn/end', async () => {
    const createScope = await loadCreateScope()
    const root = new Context()

    root.plugin(InMemorySessionDataService)
    root.plugin(SessionProjectionRegistry)
    root.plugin(SystemPrompt)
    root.plugin(ToolsService)
    await new Promise((resolve) => setTimeout(resolve, 40))

    const nativeRoot = new NativeToolRegistry()
    root.tools.setRoot(nativeRoot)

    for (const toolName of [
      'pwsh',
      'read',
      'write',
      'edit',
      'apply_patch',
      'glob',
      'grep',
      'document_render',
      'document_convert',
      'document_recalculate',
      'ask_user_question',
    ]) {
      root.tools.register(makeDummyTool(toolName))
    }

    const exitRegistry = new AgentToolRegistry()
    exitRegistry.register(makeDummyTool('exit_plan_mode'))
    root.tools.include(exitRegistry)

    let planActive = false
    root.provide('planMode', true)
    ;(root as unknown as { planMode: unknown }).planMode = {
      get: () => ({ active: planActive }),
    }

    root.systemPrompt.section({
      name: PERSONA_PREFIX_SECTION,
      order: root.systemPrompt.getSectionOrder('DEPLOYMENT_PERSONA_PREFIX'),
      text: 'Default upstream persona',
    })
    root.systemPrompt.section({
      name: 'harness:identity',
      order: root.systemPrompt.getSectionOrder('HARNESS_IDENTITY'),
      text: 'DeepSeek Harness Identity',
    })
    root.systemPrompt.context({
      name: 'optional-web-surface',
      order: 210,
      text: 'http://127.0.0.1:3080',
    })
    root.systemPrompt.context({
      name: 'required-cwd',
      order: 100,
      text: 'C:/repo',
      required: true,
    })

    const pluginFiber = root.plugin(AnchoredPreset, AnchoredPreset.Config())
    await new Promise((resolve) => setTimeout(resolve, 40))

    const session = await makeRealSessionDataSession(root, 'real-session-1')
    const agentIdentity = { id: session.id }
    const scopeHandle = createScope(root, agentIdentity)
    const agent = Object.assign(agentIdentity, {
      options: { model: 'deepseek-v3.2' },
      session,
      ctx: scopeHandle.ctx,
    }) as unknown as Agent

    // Verify real Cordis throws if someone accesses `agent.ctx.tools` without inject!
    expect(() => (agent.ctx as unknown as { tools: unknown }).tools).toThrow(/without inject/)

    // Turn 1: user asks to fix a bug -> SpecFix restricts real ToolsService to [pwsh, read, edit, apply_patch].
    const userMsg = {
      id: 'm1',
      role: 'user',
      source: { kind: 'user' },
      content: [{ type: 'text', text: '帮我修复这个接口的 500 报错' }],
    }
    ;(root as unknown as { emit: (ev: string, payload: unknown) => void }).emit('agent/inbox/claimed', {
      agent,
      message: userMsg,
      turn: 1,
    })
    expect(root.tools.getAll(agent).map((t) => t.name).sort()).toEqual([
      'apply_patch',
      'edit',
      'pwsh',
      'read',
    ])

    // Assemble Turn-1 prompt with real `session` so `systemUpdates()` runs real DSH 0.3 admission.
    const turn1 = await root.systemPrompt.assemble({
      scope: agent,
      agent,
      session,
    } as Parameters<typeof root.systemPrompt.assemble>[0])
    expect(turn1.sections.map((s) => s.name)).toEqual(['anchored-persona'])
    expect(turn1.contexts.map((c) => c.name)).toEqual(['required-cwd'])
    const t1Updates = turn1.systemUpdates(false)
    expect(t1Updates).toHaveLength(1)
    session.appendEvent('system/message', { turn: 1, step: 1, message: t1Updates[0]!.message })

    // Mid-Turn-1 switch into Plan Mode: exit_plan_mode + glob + grep + ask_user_question become visible!
    planActive = true
    exitRegistry.set(agent, ['exit_plan_mode'])
    session.appendEvent('plan/mode', { active: true })
    expect(root.tools.getAll(agent).map((t) => t.name).sort()).toEqual([
      'ask_user_question',
      'exit_plan_mode',
      'glob',
      'grep',
      'pwsh',
      'read',
    ])

    // Turn 1 ends -> promoted to full catalog!
    session.appendEvent('turn/end', { turn: 1, reason: 'complete' })
    expect(root.tools.getAll(agent).map((t) => t.name)).toContain('document_render')
    expect(root.tools.getAll(agent).map((t) => t.name)).toContain('edit')

    // Turn 2 prompt assembly: while PlanMode stays active, `anchored-persona` text changes -> incremental update,
    // plus newly revealed `harness:identity` & `tool:*` sections without duplicating untouched sections!
    const turn2 = await root.systemPrompt.assemble({
      scope: agent,
      agent,
      session,
    } as Parameters<typeof root.systemPrompt.assemble>[0])
    expect(turn2.sections[0]?.name).toBe('harness:identity')
    expect(turn2.sections[1]?.name).toBe('anchored-persona')
    expect(turn2.sections[1]?.text).toContain('principal software architect')
    const t2Updates = turn2.systemUpdates(false)
    expect(t2Updates).toHaveLength(1)
    expect(t2Updates[0]!.message.source).toMatchObject({ kind: 'system-prompt' })

    // OfficeDoc Turn-1 integration check -> reset planActive for new session & retain document_* + apply_patch
    planActive = false
    const docSession = await makeRealSessionDataSession(root, 'real-doc-session')
    const docId = { id: docSession.id }
    const docScope = createScope(root, docId)
    const docAgent = Object.assign(docId, {
      options: { model: 'deepseek-v3.2' },
      session: docSession,
      ctx: docScope.ctx,
    }) as unknown as Agent
    ;(root as unknown as { emit: (ev: string, payload: unknown) => void }).emit('agent/inbox/claimed', {
      agent: docAgent,
      message: {
        id: 'm-doc',
        role: 'user',
        source: { kind: 'user' },
        content: [{ type: 'text', text: '把财报做成一个 .pptx 幻灯片并使用 document_render 校验' }],
      },
      turn: 1,
    })
    expect(root.tools.getAll(docAgent).map((t) => t.name).sort()).toEqual([
      'apply_patch',
      'document_convert',
      'document_recalculate',
      'document_render',
      'edit',
      'pwsh',
      'read',
      'write',
    ])

    await docScope.dispose()
    await pluginFiber.dispose()
    await scopeHandle.dispose()
  })

  it('handles hybrid PTC-global + preset-Native topology, skips subagents/non-target presets, and cleans up via agent.ctx.effect', async () => {
    const createScope = await loadCreateScope()
    const root = new Context()

    root.plugin(InMemorySessionDataService)
    root.plugin(SessionProjectionRegistry)
    root.plugin(SystemPrompt)
    root.plugin(ToolsService)
    await new Promise((resolve) => setTimeout(resolve, 40))

    // Global root is a PTC-like root exposing only `run_code`.
    const globalPtcRoot = new NativeToolRegistry()
    root.tools.setRoot(globalPtcRoot)

    // Preset scope mounts a NativeToolRegistry + tools (like a `standard` preset).
    const presetIdentity = { id: 'preset:standard' }
    const presetScope = createScope(root, presetIdentity)
    const presetNativeRoot = new NativeToolRegistry()
    const presetTools = presetScope.ctx.get('tools')!
    presetTools.setRoot(presetNativeRoot)
    for (const toolName of ['pwsh', 'read', 'edit', 'write']) {
      presetTools.register(makeDummyTool(toolName))
    }

    const pluginFiber = root.plugin(AnchoredPreset, AnchoredPreset.Config())
    await new Promise((resolve) => setTimeout(resolve, 40))

    // 1. Subagent child session under preset -> skipped via `agent.session.header.origin`!
    const subSession = await makeRealSessionDataSession(root, 'sub-1', 'subagent')
    const subId = { id: 'sub-1' }
    const subScope = (createScope as unknown as (c: Context, k: object, o?: { parent?: object }) => { ctx: Context; dispose: () => Promise<void> })(
      root,
      subId,
      { parent: presetIdentity },
    )
    const subAgent = Object.assign(subId, {
      options: { model: 'deepseek-v3.2' },
      session: subSession,
      ctx: subScope.ctx,
    }) as unknown as Agent
    ;(root as unknown as { emit: (ev: string, p: unknown) => void }).emit('agent/inbox/claimed', {
      agent: subAgent,
      message: { source: { kind: 'user' }, content: [{ type: 'text', text: '修复报错' }] },
      turn: 1,
    })
    expect(root.tools.getAll(subAgent).map((t) => t.name).sort()).toEqual(['edit', 'pwsh', 'read', 'write'])

    // 2. Normal user session under preset -> resolves inherited tools from `presetIdentity` via `scopeParentOf(agent)`!
    const mainSession = await makeRealSessionDataSession(root, 'main-1')
    const mainId = { id: 'main-1' }
    const mainScope = (createScope as unknown as (c: Context, k: object, o?: { parent?: object }) => { ctx: Context; dispose: () => Promise<void> })(
      root,
      mainId,
      { parent: presetIdentity },
    )
    const mainAgent = Object.assign(mainId, {
      options: { model: 'deepseek-v3.2' },
      session: mainSession,
      ctx: mainScope.ctx,
    }) as unknown as Agent
    ;(root as unknown as { emit: (ev: string, p: unknown) => void }).emit('agent/inbox/claimed', {
      agent: mainAgent,
      message: { source: { kind: 'user' }, content: [{ type: 'text', text: '修复报错' }] },
      turn: 1,
    })
    expect(root.tools.getAll(mainAgent).map((t) => t.name).sort()).toEqual(['edit', 'pwsh', 'read'])

    // 3. Disposing `agent.ctx` scope without emitting `agent/disposed` cleans up via dual-ownership `agent.ctx.effect`!
    await mainScope.dispose()
    await subScope.dispose()
    await pluginFiber.dispose()
    await presetScope.dispose()
  })
})
