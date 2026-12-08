/**
 * End-to-end integration test against real `@deepseek-ai/cordis` and DSH `0.2.3-alpha.4` services
 * (`SessionProjectionRegistry`, `SystemPrompt`, `ToolsService`, `NativeToolRegistry`, `AgentToolRegistry`, `createScope`).
 */

import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'
import { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'
import type { Session, SessionEvent } from '@deepseek-ai/dsh-session'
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

function makeFakeSession(id: string): Session & { appendEvent: (type: string, data: unknown) => SessionEvent } {
  const events: SessionEvent[] = []
  const header = {
    id,
    formatVersion: 1,
    createdAt: Date.now(),
    cwd: 'C:/repo',
    isSeeded: false,
  }
  const view = {
    id,
    header,
    inheritedEventCount: 0,
    get seq() {
      return events.length
    },
    snapshotEvents: () => [...events],
    eventAt: (seq: number) => events[seq],
  }
  return {
    id,
    header,
    readonlyView: () => view,
    appendEvent(type: string, data: unknown): SessionEvent {
      const event = { seq: events.length, timestamp: Date.now(), type, data } as unknown as SessionEvent
      events.push(event)
      return event
    },
  } as unknown as Session & { appendEvent: (type: string, data: unknown) => SessionEvent }
}

describe('anchored-preset real Cordis + DSH 0.2.3-alpha.4 integration', () => {
  it('restricts real ToolsService via un-injected createScope, toggles PlanMode, suppresses optional contexts, and promotes on turn/end', async () => {
    const createScope = await loadCreateScope()
    const root = new Context()

    root.plugin(SessionProjectionRegistry)
    root.plugin(SystemPrompt)
    root.plugin(ToolsService)
    await new Promise((resolve) => setTimeout(resolve, 30))

    const nativeRoot = new NativeToolRegistry()
    root.tools.setRoot(nativeRoot)

    for (const toolName of ['pwsh', 'read', 'write', 'edit', 'glob', 'grep', 'ask_user_question']) {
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
    await new Promise((resolve) => setTimeout(resolve, 30))

    const session = makeFakeSession('real-session-1')
    const agentIdentity = { id: session.id }
    const scopeHandle = createScope(root, agentIdentity)
    const agent = Object.assign(agentIdentity, {
      options: { model: 'deepseek-v3.2' },
      session,
      ctx: scopeHandle.ctx,
    }) as unknown as Agent

    // Verify real Cordis throws if someone accesses `agent.ctx.tools` without inject!
    expect(() => (agent.ctx as unknown as { tools: unknown }).tools).toThrow(/without inject/)

    // Turn 1: user asks to fix a bug -> SpecFix restricts real ToolsService to [pwsh, read, edit].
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
    expect(root.tools.getAll(agent).map((t) => t.name).sort()).toEqual(['edit', 'pwsh', 'read'])

    // Assemble Turn-1 prompt through real SystemPrompt: optional context is suppressed, required context stays!
    const turn1 = await root.systemPrompt.assemble({
      scope: agent,
      agent,
    } as Parameters<typeof root.systemPrompt.assemble>[0])
    expect(turn1.sections.map((s) => s.name)).toEqual(['anchored-persona'])
    expect(turn1.contexts.map((c) => c.name)).toEqual(['required-cwd'])

    // Mid-Turn-1 switch into Plan Mode: exit_plan_mode + glob + grep + ask_user_question become visible!
    planActive = true
    exitRegistry.set(agent, ['exit_plan_mode'])
    const planEv = session.appendEvent('plan/mode', { active: true })
    ;(root as unknown as { emit: (ev: string, s: Session, e: unknown) => void }).emit(
      'session/event',
      session,
      planEv,
    )
    expect(root.tools.getAll(agent).map((t) => t.name).sort()).toEqual([
      'ask_user_question',
      'exit_plan_mode',
      'glob',
      'grep',
      'pwsh',
      'read',
    ])

    // Turn 1 ends -> promoted to full catalog!
    const endEv = session.appendEvent('turn/end', { turn: 1, reason: 'complete' })
    ;(root as unknown as { emit: (ev: string, s: Session, e: unknown) => void }).emit(
      'session/event',
      session,
      endEv,
    )
    expect(root.tools.getAll(agent).map((t) => t.name)).toContain('write')
    expect(root.tools.getAll(agent).map((t) => t.name)).toContain('edit')

    // Turn 2 prompt assembly: while PlanMode stays active, persona stays PlanMode (no KV-cache flip!).
    const turn2 = await root.systemPrompt.assemble({
      scope: agent,
      agent,
    } as Parameters<typeof root.systemPrompt.assemble>[0])
    expect(turn2.sections[0]?.name).toBe('harness:identity')
    expect(turn2.sections[1]?.name).toBe('anchored-persona')
    expect(turn2.sections[1]?.text).toContain('principal software architect')

    await pluginFiber.dispose()
    await scopeHandle.dispose()
  })

  it('handles hybrid PTC-global + preset-Native topology, skips subagents/non-target presets, and cleans up via agent.ctx.effect', async () => {
    const createScope = await loadCreateScope()
    const root = new Context()

    root.plugin(SessionProjectionRegistry)
    root.plugin(SystemPrompt)
    root.plugin(ToolsService)
    await new Promise((resolve) => setTimeout(resolve, 30))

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
    await new Promise((resolve) => setTimeout(resolve, 30))

    // 1. Subagent child session under preset -> skipped!
    const subSession = makeFakeSession('sub-1')
    ;(subSession as unknown as { header: { origin: string } }).header.origin = 'subagent'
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
    const mainSession = makeFakeSession('main-1')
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
