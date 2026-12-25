import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { Config, toCoreConfig } from '../../src/config.js'
import {
  EXPECTED_ABI_VERSION,
  NativeUnavailableError,
  loadAnchoredRuntime,
  nativePlatformArch,
  resolveNativeModulePath,
} from '../../src/native.js'

function defaultCoreConfigJson(): string {
  return toCoreConfig(Config(), [500, 600, 800, 9900])
}

describe('anchored_core.node native contract', () => {
  it('verifies ABI handshake, crate version, and event-type tables', () => {
    const rt = loadAnchoredRuntime(defaultCoreConfigJson())
    try {
      expect(rt.abiVersion()).toBe(EXPECTED_ABI_VERSION)
      expect(rt.coreVersion()).toBe('0.5.0')
      expect(rt.foldableEventTypes()).toEqual([
        'user/message',
        'tool/call',
        'tool/ptc-dispatch-start',
        'tool/ptc-dispatch',
        'turn/end',
      ])
      expect(rt.liveEventTypes()).toContain('plan/mode')
    } finally {
      rt.dispose()
    }
  })

  it('returns null from projectionApply when state is unchanged (same-reference rule)', () => {
    const rt = loadAnchoredRuntime(defaultCoreConfigJson())
    try {
      const s0 = rt.projectionInit()
      expect(s0).toEqual({ mode: null, promoted: false })

      expect(rt.projectionApply(s0, { type: 'step/end' })).toBeNull()
      expect(rt.projectionApply(s0, { type: 'turn/end' })).toBeNull()
      expect(rt.projectionApply(s0, { type: 'plan/mode' })).toBeNull()

      const s1 = rt.projectionApply(s0, {
        type: 'user/message',
        data: { source: { kind: 'user' }, content: [{ type: 'text', text: '修复这个 500 报错' }] },
      })
      expect(s1).toEqual({ mode: 'spec', promoted: false })

      const s2 = rt.projectionApply(s1!, { type: 'turn/end' })
      expect(s2).toEqual({ mode: 'spec', promoted: true })
      expect(rt.projectionApply(s2!, { type: 'tool/call' })).toBeNull()
    } finally {
      rt.dispose()
    }
  })

  it('tolerates malformed event payloads and huge 10 MB content blocks without throwing', () => {
    const rt = loadAnchoredRuntime(defaultCoreConfigJson())
    try {
      const s0 = rt.projectionInit()
      expect(rt.projectionApply(s0, { type: 123, data: 'bad' } as unknown as object)).toBeNull()
      expect(rt.projectionApply(s0, { type: 'user/message' })).toBeNull()
      expect(
        rt.projectionApply(s0, {
          type: 'user/message',
          data: { message: { source: { kind: 'user' }, content: [42, { text: '你好' }] } },
        }),
      ).toEqual({ mode: 'weak', promoted: false })

      const huge = 'x'.repeat(10 * 1024 * 1024)
      const classified = rt.projectionApply(s0, {
        type: 'user/message',
        data: {
          source: { kind: 'user' },
          content: [{ type: 'text', text: '修复 panic ' }, { type: 'text', text: huge }],
        },
      })
      expect(classified).toEqual({ mode: 'spec', promoted: false })

      // Content block cap (MAX_CONTENT_BLOCKS = 256): bounds synchronous FFI work on huge block arrays.
      const manyEmptyBlocks = Array.from({ length: 300 }, () => ({ type: 'image' }))
      const withinCap = rt.projectionApply(s0, {
        type: 'user/message',
        data: {
          source: { kind: 'user' },
          content: [...manyEmptyBlocks.slice(0, 10), { type: 'text', text: '使用 document_render 导出报告' }],
        },
      })
      expect(withinCap).toEqual({ mode: 'office_doc', promoted: false })

      const beyondCap = rt.projectionApply(s0, {
        type: 'user/message',
        data: {
          source: { kind: 'user' },
          content: [...manyEmptyBlocks, { type: 'text', text: '修复报错' }],
        },
      })
      expect(beyondCap).toBeNull()

      const prepared = rt.prepare(
        'office-s1',
        { mode: 'office_doc', promoted: false },
        null,
        {
          visibleTools: ['pwsh', 'read', 'write', 'apply_patch', 'document_render', 'document_convert'],
          inheritedTools: ['pwsh', 'read', 'write', 'apply_patch', 'document_render', 'document_convert'],
          planActive: false,
        },
      )
      expect(prepared.restrictAllow).toEqual(['pwsh', 'read', 'write', 'apply_patch', 'document_render', 'document_convert'])

      const plan = rt.assemblePrompt('office-s1', 'deepseek-v3.2', false, [
        { name: 'deployment:persona-prefix', order: 0, hasText: true },
        { name: 'tool:document', order: 2900, hasText: true },
        { name: 'output:schema', order: 9900, hasText: true },
      ])
      expect(plan?.keep).toEqual([2])
    } finally {
      rt.dispose()
    }
  })

  it('throws actionable NativeUnavailableError on missing addon or rejected config', () => {
    expect(() =>
      loadAnchoredRuntime(defaultCoreConfigJson(), { modulePath: 'C:/nonexistent/anchored_core.node' }),
    ).toThrowError(NativeUnavailableError)

    try {
      loadAnchoredRuntime('{"schemaVersion":1}')
      expect.unreachable('expected invalid-config error')
    } catch (error) {
      expect(error).toBeInstanceOf(NativeUnavailableError)
      expect((error as NativeUnavailableError).reason).toBe('invalid-config')
    }
  })

  it('reports load-failed, invalid-module, init-failed, and abi-mismatch via NativeUnavailableError', () => {
    expect(nativePlatformArch('linux', 'x64')).toBe('linux-x64')
    expect(resolveNativeModulePath('darwin', 'arm64')).toContain('darwin-arm64')

    const dir = mkdtempSync(join(tmpdir(), 'anchored-native-test-'))
    try {
      const expectReason = (filename: string, code: string, reason: NativeUnavailableError['reason']) => {
        const filePath = join(dir, filename)
        writeFileSync(filePath, code, 'utf8')
        try {
          loadAnchoredRuntime(defaultCoreConfigJson(), { modulePath: filePath })
          expect.unreachable(`expected ${reason}`)
        } catch (error) {
          expect(error).toBeInstanceOf(NativeUnavailableError)
          expect((error as NativeUnavailableError).reason).toBe(reason)
        }
      }

      expectReason('broken.cjs', 'syntax error {{{', 'load-failed')
      expectReason('empty.cjs', 'module.exports = {}', 'invalid-module')
      expectReason(
        'init-fail.cjs',
        'module.exports = { AnchoredRuntime: class { constructor() { throw new Error("boom") } } }',
        'init-failed',
      )
      expectReason(
        'abi-mismatch.cjs',
        'module.exports = { default: { AnchoredRuntime: class { abiVersion() { return 999 } dispose() {} } } }',
        'abi-mismatch',
      )
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it('validates user Config via Schemastery defaults and bounds', () => {
    const resolved = Config()
    expect(resolved).toEqual({
      promoteOnTurnEnd: true,
      preserveGuardrailSections: true,
      clearOptionalContexts: true,
      fullPowerAutoDetect: true,
      maxClassifyBytes: 32_768,
      skipSubagents: true,
      targetPresets: ['anchored'],
      debug: false,
    })
    expect(() => Config({ maxClassifyBytes: 16 } as ReturnType<typeof Config>)).toThrow()
  })

  it('supports Full-Power ("满血模式") intent detection, negation guard, and manual toggle', () => {
    const rt = loadAnchoredRuntime(defaultCoreConfigJson())
    try {
      const s0 = rt.projectionInit()
      const negated = rt.projectionApply(s0, {
        type: 'user/message',
        data: { source: { kind: 'user' }, content: [{ type: 'text', text: '不要满血模式，帮我修复登录报错' }] },
      })
      expect(negated?.mode).toBe('spec')
      expect(Boolean(negated?.fullPower)).toBe(false)

      const fpDir = rt.prepare(
        'fp-session',
        rt.projectionInit(),
        { source: { kind: 'user' }, content: [{ type: 'text', text: '开启满血模式，不计token消耗重构核心逻辑' }] },
        { visibleTools: ['pwsh', 'read', 'edit', 'jira_sync'], inheritedTools: ['pwsh', 'read', 'edit', 'jira_sync'], planActive: false },
      )
      expect(fpDir.fullPower).toBe(true)
      expect(fpDir.restrictAllow).toBeUndefined()
      expect(rt.isFullPower?.('fp-session')).toBe(true)

      const fpPlan = rt.assemblePrompt('fp-session', 'deepseek-v3.2', false, [
        { name: 'deployment:persona-prefix', order: 0, hasText: true },
        { name: 'tool:pwsh', order: 1010, hasText: true },
      ])
      expect(fpPlan?.personaText).toContain('FULL-POWER MODE')
      expect(fpPlan?.keep).toEqual([1])

      const exitDir = rt.setFullPower?.('fp-session', false)
      expect(exitDir?.fullPower).toBe(false)
      expect(rt.isFullPower?.('fp-session')).toBe(false)
    } finally {
      rt.dispose()
    }
  })
})
